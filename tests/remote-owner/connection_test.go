// The desktop opens its own connection here, and every desktop is a real process with its own data. Between it and the
// controller stands a network that can stall, lose an answer and come back. The controller keeps its real times.
package control

import (
	"bufio"
	"bytes"
	"crypto/ecdsa"
	"crypto/elliptic"
	"crypto/rand"
	"crypto/tls"
	"crypto/x509"
	"crypto/x509/pkix"
	"encoding/json"
	"fmt"
	"io"
	"maps"
	"math/big"
	"net"
	"net/http"
	"net/http/httptest"
	"net/url"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/gorilla/websocket"
)

// zcNetwork passes TCP connections on. It only looks at whether one asks for a WebSocket.
type zcNetwork struct {
	listener net.Listener
	upstream string
	mu       sync.Mutex
	lines    []*zcLine
	held     []*zcLine // Stalled ones. Without an owner, the runtime would close them after a while.
	sockets  int
	deaf     int // So many further attempts get to the controller, but its greeting does not come back.
	down     bool
}

type zcLine struct {
	near, far net.Conn
	stalled   atomic.Bool // Nothing arrives any more, not even the end. Both sides stay open.
}

func zcOpenNetwork(t *testing.T, server *httptest.Server) *zcNetwork {
	t.Helper()
	listener, err := net.Listen("tcp4", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	n := &zcNetwork{listener: listener, upstream: server.Listener.Addr().String()}
	t.Cleanup(func() {
		_ = listener.Close()
		n.mu.Lock()
		defer n.mu.Unlock()
		for _, line := range append(n.lines, n.held...) {
			line.end()
		}
	})
	go func() {
		for {
			near, err := listener.Accept()
			if err != nil {
				return
			}
			go n.carry(near)
		}
	}()
	return n
}

func (n *zcNetwork) carry(near net.Conn) {
	first := make([]byte, 32<<10)
	size, err := near.Read(first)
	if err != nil {
		_ = near.Close()
		return
	}
	far, err := net.Dial("tcp4", n.upstream)
	if err != nil {
		_ = near.Close()
		return
	}
	line := &zcLine{near: near, far: far}
	deaf := false
	n.mu.Lock()
	down := n.down
	if !down && bytes.HasPrefix(first[:size], []byte("GET /workspace/ws ")) {
		n.lines = append(n.lines, line)
		n.sockets++
		if deaf = n.deaf > 0; deaf {
			n.deaf--
		}
	}
	n.mu.Unlock()
	if down {
		line.end()
		return
	}
	go line.pass(far, io.MultiReader(bytes.NewReader(first[:size]), near))
	if !deaf {
		line.pass(near, far)
		return
	}
	// The controller has decided and replaced the old connection, but only the first half of its answer arrives.
	answer := bufio.NewReader(far)
	for {
		row, err := answer.ReadBytes('\n')
		if err != nil {
			return
		}
		_, _ = near.Write(row)
		if len(row) == 2 {
			line.stalled.Store(true)
			return
		}
	}
}

func (l *zcLine) pass(to io.Writer, from io.Reader) {
	data := make([]byte, 32<<10)
	for {
		size, err := from.Read(data)
		if l.stalled.Load() {
			return
		}
		if size > 0 {
			if _, failed := to.Write(data[:size]); failed != nil {
				err = failed
			}
		}
		if err != nil {
			l.end()
			return
		}
	}
}

func (l *zcLine) end() {
	_ = l.near.Close()
	_ = l.far.Close()
}

// stall takes the network away from every connection that is open now. New ones work.
func (n *zcNetwork) stall() []*zcLine {
	n.mu.Lock()
	defer n.mu.Unlock()
	lines := n.lines
	n.lines, n.held = nil, append(n.held, lines...)
	for _, line := range lines {
		line.stalled.Store(true)
	}
	return lines
}

// cut ends every connection for both sides and lets nobody through until the network is given back.
func (n *zcNetwork) cut(down bool) {
	n.mu.Lock()
	defer n.mu.Unlock()
	n.down = down
	for _, line := range n.lines {
		line.end()
	}
	n.lines = nil
}

func (n *zcNetwork) attempts() int {
	n.mu.Lock()
	defer n.mu.Unlock()
	return n.sockets
}

// zcDesktop is one running process. It answers one step at a time.
type zcDesktop struct {
	pipe    *net.TCPConn
	answers *bufio.Scanner
	native  *zcNative
}

type zcSeen struct {
	Presence   map[string]struct{ Main, Parallel string }
	Remote     string
	SignedIn   bool
	Checked    bool // The lists of the account were read. The window offers no decision before.
	Problem    string
	Host       json.RawMessage
	Found      bool
	Locked     bool
	Answer     string
	Projects   []zcProject
	Open       []bool // Whether each project is open on the connection.
	RunID      string
	Idle       bool   // A completed execution can still be selected for its output.
	LastResult string // Identity of the last terminal on disk, not the current subscription.
	Waiting    string
	Responses  int
	Performed  bool
	Results    int
	History    []string
	Received   []struct {
		ID     string
		Blocks []string
	}
	// Of both chats of each project. The user has ended the delivery of some results, which are history then.
	Tasks      [][2]struct{ Inputs, Unsaved, Ended int }
	Deliveries map[string]zcWaiting // By project, only of those where a result waits.
}

// zcWaiting is what the window tells about the results of one project that the controller has not saved.
type zcWaiting struct {
	Waiting int // They go out by themselves.
	Issues  []zcIssue
}

type zcIssue struct {
	ChatArea, Cause, Standing string
	Count                     int
	Records                   []zcRecord // Those whose delivery the user may end.
}

type zcRecord struct {
	ID, ExecutionID, Status string
	OccurredAt              int64
}

// zcProject is what names a project on its own computer.
type zcProject struct{ ID, Path, Parallel string }

func zcStartDesktop(t *testing.T, port int, test string) *zcDesktop {
	t.Helper()
	endpoint, err := url.Parse(fmt.Sprintf("http://127.0.0.1:%d", port))
	if err != nil {
		t.Fatal(err)
	}
	pipe, native := zcStartNative(t, endpoint, test)
	return &zcDesktop{pipe, bufio.NewScanner(pipe), native}
}

func (d *zcDesktop) do(t *testing.T, kind string, fields map[string]any) zcSeen {
	t.Helper()
	step := map[string]any{"do": kind}
	for name, value := range fields {
		step[name] = value
	}
	raw, err := json.Marshal(step)
	if err != nil || d.pipe.SetDeadline(time.Now().Add(30*time.Second)) != nil {
		t.Fatal("invalid step", err)
	}
	if _, err = d.pipe.Write(append(raw, '\n')); err != nil || !d.answers.Scan() {
		t.Fatal("the desktop did not answer", kind, err, d.answers.Err())
	}
	var seen zcSeen
	if err = json.Unmarshal(d.answers.Bytes(), &seen); err != nil {
		t.Fatal(err)
	}
	return seen
}

// act is one decision of the user in the window.
func (d *zcDesktop) act(t *testing.T, kind string, details ...map[string]any) zcSeen {
	t.Helper()
	action := map[string]any{"kind": kind}
	for _, fields := range details {
		maps.Copy(action, fields)
	}
	return d.do(t, "act", map[string]any{"action": action})
}

func (d *zcDesktop) until(t *testing.T, remote string) zcSeen {
	t.Helper()
	seen := d.do(t, "until", map[string]any{"remote": remote})
	if !seen.Found {
		t.Fatalf("still %s instead of %s", seen.Remote, remote)
	}
	return seen
}

// crash ends the process without a goodbye, as a lost power supply would.
func (d *zcDesktop) crash(t *testing.T) {
	t.Helper()
	if err := d.native.cmd.Process.Kill(); err != nil {
		t.Fatal(err)
	}
	_ = d.native.cmd.Wait()
	_ = d.pipe.Close()
}

func (d *zcDesktop) quit(t *testing.T) time.Duration {
	t.Helper()
	begun := time.Now()
	d.do(t, "quit", nil)
	took := time.Since(begun)
	_ = d.pipe.Close()
	d.native.passed(t)
	return took
}

// zcHosts returns the connections of the one application, and there is never more than one.
func zcHosts(t *testing.T, app *Server) *Peer {
	t.Helper()
	app.mu.Lock()
	defer app.mu.Unlock()
	if len(app.hosts) > 1 || len(app.peers) != len(app.hosts) {
		t.Fatal("more than one connection at once", len(app.hosts), len(app.peers))
	}
	for _, p := range app.hosts {
		return p
	}
	return nil
}

// zcNextHost waits until another connection has taken the place of this one.
func zcNextHost(t *testing.T, app *Server, old *Peer) *Peer {
	t.Helper()
	for end := time.Now().Add(20 * time.Second); time.Now().Before(end); time.Sleep(5 * time.Millisecond) {
		if p := zcHosts(t, app); p != nil && p != old {
			return p
		}
	}
	t.Fatal("the connection was not replaced")
	return nil
}

func zcEnded(p *Peer) bool {
	select {
	case <-p.done:
		return true
	default:
		return false
	}
}

// D01. Count every HTTP or socket attempt, not only successful registrations.
// The separate test-control pipe is never an endpoint of the remote service.
func TestZoneCodeLocalOnly(t *testing.T) {
	var attempts atomic.Int32
	sink := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		attempts.Add(1)
		w.WriteHeader(http.StatusServiceUnavailable)
	}))
	defer sink.Close()
	d := zcStartDesktop(t, sink.Listener.Addr().(*net.TCPAddr).Port, "remote::hub::tests::controller::controller_connection")
	started := d.do(t, "start", map[string]any{"root": t.TempDir(), "projects": 1, "blank": true})
	if len(started.Projects) != 1 {
		t.Fatal("missing private project")
	}
	main := map[string]any{"project": 0}
	d.do(t, "observe", main)
	run := d.do(t, "private", main).RunID
	zcUntil(t, "local input", func() bool {
		x := d.do(t, "inspect", main)
		return run != "" && x.RunID == run && x.Waiting == "question" && len(x.Received) == 1 && x.Received[0].ID == run
	})
	d.do(t, "reply", map[string]any{"project": 0, "runId": run})
	var completed zcSeen
	t.Cleanup(func() {
		if t.Failed() {
			t.Logf("local probe: idle=%t waiting=%t inputs=%d replies=%d results=%d history=%d", completed.Idle, completed.Waiting != "", len(completed.Received), completed.Responses, completed.Results, len(completed.History))
		}
	})
	zcUntil(t, "local result", func() bool {
		completed = d.do(t, "inspect", main)
		return completed.Idle && completed.Results > 0
	})
	if completed.LastResult != run || completed.Waiting != "" || completed.Results != 1 || len(completed.History) != 1 || completed.Responses != 1 {
		t.Fatal("local terminal, history or response count", completed.Results, len(completed.History), completed.Responses)
	}
	d.do(t, "switch", main)
	if x := d.do(t, "inspect", main); x.Results != 0 || len(x.History) != 0 {
		t.Fatal("the new conversation inherited private history")
	}
	parallel := map[string]any{"project": 0, "parallel": true}
	d.do(t, "move-original", parallel)
	moved := d.do(t, "inspect", parallel)
	if moved.LastResult != run || moved.Results != 1 || len(moved.History) != 1 || moved.History[0] != completed.History[0] || len(moved.Received) != 0 {
		t.Fatal("local move lost or replayed the task")
	}
	seen := d.act(t, "wake")
	if seen.SignedIn || seen.Remote != "disconnected" || len(seen.Open) != 1 || seen.Open[0] || len(seen.Deliveries) != 0 {
		t.Fatal("local use started remote access")
	}
	tasks := d.do(t, "tasks", nil).Tasks
	if len(tasks) != 1 {
		t.Fatal("missing chat counters")
	}
	pending := tasks[0][0].Unsaved + tasks[0][1].Unsaved
	inputs := len(d.do(t, "inspect", main).Received)
	d.quit(t)
	if inputs != 1 || pending != 0 || attempts.Load() != 0 {
		t.Fatal("unexpected input, report or network attempt", inputs, pending, attempts.Load())
	}
	zcEvidence(t, "passed", map[string]int{"projects": len(started.Projects), "inputs": inputs, "movedResults": moved.Results, "parallelInputs": len(moved.Received), "pending": pending, "requests": int(attempts.Load())})
}

func TestZoneCodeConnection(t *testing.T) {
	app, server, _ := fixture(t)
	network := zcOpenNetwork(t, server)
	port := network.listener.Addr().(*net.TCPAddr).Port
	counts := map[string]int{}
	start := func(home string, host json.RawMessage) *zcDesktop {
		d := zcStartDesktop(t, port, "remote::hub::tests::controller::controller_connection")
		if d.do(t, "start", map[string]any{"root": home, "host": host}).Locked {
			t.Fatal("the data directory is in use")
		}
		counts["processes"]++
		return d
	}
	// quiet requires that nobody tries anything, although every process is told that the network is back.
	quiet := func(processes ...*zcDesktop) {
		t.Helper()
		before := network.attempts()
		for range 3 {
			for _, d := range processes {
				d.act(t, "wake")
			}
		}
		time.Sleep(700 * time.Millisecond)
		if n := network.attempts() - before; n != 0 {
			t.Fatal("unexpected attempts", n)
		}
	}

	// The first start registers the application by itself and opens one connection.
	homes := []string{t.TempDir(), t.TempDir(), t.TempDir()}
	first := start(homes[0], nil)
	host := first.until(t, "online").Host
	current := zcHosts(t, app)
	if current == nil || current.computer != "a" || string(host) == "null" || network.attempts() != 1 {
		t.Fatal("expected one connection of a registered application")
	}
	app.store.View(func(st State) { counts["registered"] = len(st.Ownership["u"].Hosts) })
	counts["opened"]++

	// D19: the same data directory belongs to one process. The second one never gets as far as a connection.
	twin := zcStartDesktop(t, port, "remote::hub::tests::controller::controller_connection")
	if !twin.do(t, "start", map[string]any{"root": homes[0], "host": host}).Locked {
		t.Fatal("two processes on the same data")
	}
	twin.quit(t)
	quiet(first)
	counts["locked"]++

	// D09: the network has changed. The old connection is still open for the controller, but the same process replaces it
	// at once and without a question to it. Several signals are one recovery.
	attempts, begun := network.attempts(), time.Now()
	old := network.stall()
	for range 3 {
		first.act(t, "wake")
	}
	next := zcNextHost(t, app, current)
	if took := time.Since(begun); took >= ownershipProbeWindow || network.attempts() != attempts+1 || !zcEnded(current) {
		t.Fatal("the same process had to wait", took, network.attempts()-attempts)
	}
	first.until(t, "online")
	counts["continued"]++
	// The late end of the old one changes nothing.
	for _, line := range old {
		line.end()
	}
	quiet(first)
	if zcHosts(t, app) != next || zcEnded(next) {
		t.Fatal("a late end closed the new connection")
	}
	counts["lateEnds"] += len(old)

	// The controller has already replaced the connection when its greeting gets lost. The process has no token for that one,
	// so the controller has to ask it first. It stays silent for the whole window and is replaced then.
	network.mu.Lock()
	network.deaf = 1
	network.mu.Unlock()
	attempts, begun = network.attempts(), time.Now()
	network.stall()
	first.act(t, "wake")
	current = zcNextHost(t, app, zcNextHost(t, app, next))
	took := time.Since(begun)
	first.until(t, "online")
	if took < ownershipProbeWindow || took > 3*ownershipProbeWindow || network.attempts() != attempts+2 {
		t.Fatal("a lost greeting was not recovered in time", took, network.attempts()-attempts)
	}
	counts["askedFirst"]++

	// D19: other processes of the same application, one of them at the same moment as another. The running one answers, so
	// they are refused and leave it alone.
	second, third := start(homes[1], host), start(homes[2], host)
	second.until(t, "inUse")
	third.until(t, "inUse")
	quiet(second, third)
	if zcHosts(t, app) != current || zcEnded(current) {
		t.Fatal("a running application lost its connection")
	}
	first.until(t, "online")
	counts["leftAlone"] += 2

	// The same identity with another proof gets nothing, and it does not disturb anybody.
	var forged map[string]any
	if json.Unmarshal(host, &forged) != nil {
		t.Fatal("unreadable identity")
	}
	forged["credential"] = "not-the-issued-one"
	raw, _ := json.Marshal(forged)
	stranger := start(t.TempDir(), raw)
	if string(stranger.until(t, "unproven").Host) != "null" {
		t.Fatal("a refused proof was kept")
	}
	quiet(stranger)
	if zcHosts(t, app) != current || zcEnded(current) {
		t.Fatal("a wrong proof ended a connection")
	}
	stranger.quit(t)
	counts["refusedProofs"]++

	// The first process is gone, but nobody told the controller. Both others try at the same moment. After the window of
	// one question one of them has the connection, and it answers for itself against the other one.
	begun = time.Now()
	network.stall()
	first.crash(t)
	second.act(t, "connect")
	third.act(t, "connect")
	settled := make(map[*zcDesktop]string)
	for len(settled) < 2 && time.Since(begun) < 4*ownershipProbeWindow {
		for _, d := range []*zcDesktop{second, third} {
			if seen := d.do(t, "look", nil); seen.Remote == "online" || seen.Remote == "inUse" {
				settled[d] = seen.Remote
			} else {
				delete(settled, d)
			}
		}
		zcHosts(t, app)
		time.Sleep(200 * time.Millisecond)
	}
	took = time.Since(begun)
	if settled[second] == settled[third] || len(settled) != 2 || took < ownershipProbeWindow {
		t.Fatal("expected exactly one successor", settled, took)
	}
	if !zcEnded(current) {
		t.Fatal("the lost connection was kept")
	}
	successor, home, loser := second, homes[1], third
	if settled[third] == "online" {
		successor, home, loser = third, homes[2], second
	}
	quiet(loser)
	counts["successors"]++

	// The user ends the connection. The controller knows it when the reply arrives, no signal undoes it, and neither does
	// the next start. Then only the user resumes it, as a new connection.
	current = zcHosts(t, app)
	if seen := successor.act(t, "disconnect"); seen.Remote != "paused" || !seen.SignedIn || !zcEnded(current) || zcHosts(t, app) != nil {
		t.Fatal("the connection was not ended", seen.Remote)
	}
	quiet(successor)
	successor.crash(t)
	successor = start(home, host)
	successor.until(t, "paused")
	quiet(successor)
	counts["paused"]++
	successor.act(t, "connect")
	successor.until(t, "online")
	current = zcHosts(t, app)
	counts["resumed"]++

	// The login ends elsewhere. The application stops, says so and keeps nothing of it.
	attempts = network.attempts()
	request, _ := http.NewRequest("POST", server.URL+"/workspace/api/v1/auth/logout", bytes.NewReader([]byte("{}")))
	request.Header.Set("Authorization", "Bearer extension-token")
	request.Header.Set("Content-Type", "application/json")
	response, err := http.DefaultClient.Do(request)
	if err != nil || response.StatusCode != 200 {
		t.Fatal("the login could not be ended", err)
	}
	_ = response.Body.Close()
	if seen := successor.until(t, "disconnected"); seen.SignedIn || seen.Problem != "expired" || !zcEnded(current) {
		t.Fatal("the ended login was kept", seen.Problem)
	}
	if n := network.attempts() - attempts; n != 1 {
		t.Fatal("expected one refused attempt", n)
	}
	quiet(successor)
	counts["endedLogins"]++

	for _, d := range []*zcDesktop{successor, loser} {
		if took := d.quit(t); took > 2*time.Second {
			t.Fatal("the application waited for its end", took)
		}
	}
	if zcHosts(t, app) != nil {
		t.Fatal("a connection survived its process")
	}
	zcEvidence(t, "passed", counts)
}

// zcAuthority issues certificates for one test only. No key of it leaves the process.
type zcAuthority struct {
	key  *ecdsa.PrivateKey
	root *x509.Certificate
}

func zcCertificate(t *testing.T, issuer *zcAuthority, change func(*x509.Certificate)) (*zcAuthority, tls.Certificate) {
	t.Helper()
	key, err := ecdsa.GenerateKey(elliptic.P256(), rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	serial, _ := rand.Int(rand.Reader, big.NewInt(1<<60))
	certificate := &x509.Certificate{SerialNumber: serial, Subject: pkix.Name{CommonName: "fixture"},
		NotBefore: time.Now().Add(-time.Hour), NotAfter: time.Now().Add(time.Hour), BasicConstraintsValid: true}
	if issuer == nil {
		certificate.IsCA, certificate.KeyUsage = true, x509.KeyUsageCertSign
		issuer = &zcAuthority{key, certificate}
	} else {
		certificate.IPAddresses, certificate.KeyUsage = []net.IP{net.IPv4(127, 0, 0, 1)}, x509.KeyUsageDigitalSignature
		certificate.ExtKeyUsage = []x509.ExtKeyUsage{x509.ExtKeyUsageServerAuth}
	}
	if change != nil {
		change(certificate)
	}
	raw, err := x509.CreateCertificate(rand.Reader, certificate, issuer.root, &key.PublicKey, issuer.key)
	if err != nil {
		t.Fatal(err)
	}
	parsed, err := x509.ParseCertificate(raw)
	if err != nil {
		t.Fatal(err)
	}
	return &zcAuthority{key, parsed}, tls.Certificate{Certificate: [][]byte{raw}, PrivateKey: key}
}

// The identity is sent only to a server that proves its name with a certificate this application trusts by itself.
func TestZoneCodeCertificates(t *testing.T) {
	known, _ := zcCertificate(t, nil, nil)
	unknown, _ := zcCertificate(t, nil, nil)
	_, good := zcCertificate(t, known, nil)
	root := make([]int, 0, len(known.root.Raw))
	for _, b := range known.root.Raw {
		root = append(root, int(b))
	}
	leaf := func(issuer *zcAuthority, change func(*x509.Certificate)) tls.Certificate {
		_, c := zcCertificate(t, issuer, change)
		return c
	}
	desktop := zcStartDesktop(t, 1, "remote::transport::tests::controller_certificates")
	counts := map[string]int{"accepted": 0, "refused": 0, "requests": 0}
	for _, c := range []struct {
		name   string
		served tls.Certificate
		root   []int
		newest uint16
		want   string
	}{
		{"known issuer", good, root, 0, "greeting"},
		{"public roots only", good, nil, 0, "Unreachable"},
		{"unknown issuer", leaf(unknown, nil), root, 0, "Unreachable"},
		{"expired", leaf(known, func(c *x509.Certificate) { c.NotAfter = time.Now().Add(-time.Minute) }), root, 0, "Unreachable"},
		{"not valid yet", leaf(known, func(c *x509.Certificate) { c.NotBefore = time.Now().Add(time.Minute) }), root, 0, "Unreachable"},
		{"another name", leaf(known, func(c *x509.Certificate) { c.IPAddresses = []net.IP{net.IPv4(127, 0, 0, 2)} }), root, 0, "Unreachable"},
		{"outdated protocol", good, root, tls.VersionTLS11, "Unreachable"},
	} {
		var requests atomic.Int32
		server := httptest.NewUnstartedServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			requests.Add(1)
			if r.Header.Get("Authorization") != "Bearer fixture" {
				return
			}
			upgrader := websocket.Upgrader{}
			if conn, err := upgrader.Upgrade(w, r, nil); err == nil {
				_ = conn.WriteMessage(websocket.TextMessage, []byte("greeting"))
				_, _, _ = conn.ReadMessage()
				_ = conn.Close()
			}
		}))
		server.TLS = &tls.Config{Certificates: []tls.Certificate{c.served}, MinVersion: tls.VersionTLS10, MaxVersion: c.newest}
		server.Config.ErrorLog = nil
		server.StartTLS()
		seen := desktop.do(t, "dial", map[string]any{"port": server.Listener.Addr().(*net.TCPAddr).Port, "root": c.root})
		server.Close()
		if seen.Answer != c.want {
			t.Fatal(c.name, seen.Answer)
		}
		counts["requests"] += int(requests.Load())
		if c.want == "greeting" {
			counts["accepted"]++
		} else {
			counts["refused"]++
		}
	}
	_ = desktop.pipe.Close()
	desktop.native.passed(t)
	zcEvidence(t, "passed", counts)
}

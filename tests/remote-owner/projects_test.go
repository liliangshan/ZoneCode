// One desktop with ten open projects against the real controller, over its own connection. A listener in between keeps
// every word that the desktop says, and it can repeat an old message in either direction.
package control

import (
	"bytes"
	"encoding/json"
	"io"
	"net"
	"net/http"
	"net/http/httptest"
	"slices"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/gorilla/websocket"
)

type zcListener struct {
	legacyWait bool // R3 controller: no remote ordinary answers.
	single     bool // Emulate a controller which has not implemented batchSyncV1.
	upstream   string
	server     *httptest.Server
	mu         sync.Mutex
	said       []string // Every request and every message of the desktop, as it sent them.
	words      []zcWord // The messages of both sides, in the order of their arrival here.
	line       *zcEnds
	opened     int
	loseArea   bool // Drop one response after the controller committed a slot change.
	lostArea   string
	recovered  bool
	areaGate   chan struct{} // A new selection may occur before the lost response is noticed.
	// change sees every message of the controller and may replace it, or lose it by returning nothing.
	change func(zcWord) []byte
}

type zcWord struct {
	desktop bool // Said by the desktop. Otherwise the controller said it.
	at      time.Time
	raw     json.RawMessage
	hostFrame
}

// zcEnds are both ends of the current connection. Only one goroutine may write to an end at a time.
type zcEnds struct {
	desktop, controller *websocket.Conn
	writing             sync.Mutex
}

func (e *zcEnds) send(toDesktop bool, raw []byte) error {
	e.writing.Lock()
	defer e.writing.Unlock()
	to := e.controller
	if toDesktop {
		to = e.desktop
	}
	_ = to.SetWriteDeadline(time.Now().Add(4 * time.Second))
	return to.WriteMessage(websocket.TextMessage, raw)
}

func (e *zcEnds) end() {
	_ = e.desktop.Close()
	_ = e.controller.Close()
}

func zcListen(t *testing.T, server *httptest.Server) *zcListener {
	t.Helper()
	l := &zcListener{upstream: server.URL}
	l.server = httptest.NewServer(l)
	t.Cleanup(func() {
		l.cut()
		l.server.Close()
	})
	return l
}

func (l *zcListener) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	if r.URL.Path == "/workspace/ws" {
		l.connect(w, r)
		return
	}
	body, err := io.ReadAll(io.LimitReader(r.Body, 1<<20))
	if err != nil {
		return
	}
	l.mu.Lock()
	l.said = append(l.said, r.Method+" "+r.RequestURI+" "+string(body))
	l.mu.Unlock()
	request, err := http.NewRequestWithContext(r.Context(), r.Method, l.upstream+r.RequestURI, bytes.NewReader(body))
	if err != nil {
		return
	}
	request.Header = r.Header.Clone()
	response, err := http.DefaultTransport.RoundTrip(request)
	if err != nil {
		return
	}
	defer response.Body.Close()
	if strings.HasSuffix(r.URL.Path, "/host/area") && response.StatusCode == http.StatusOK {
		var in areaHandoff
		if json.Unmarshal(body, &in) == nil {
			l.mu.Lock()
			lose := l.loseArea && !in.Query
			if lose {
				l.loseArea, l.lostArea = false, in.ChangeID
			} else if in.Query && l.lostArea != "" && in.ChangeID == l.lostArea {
				l.recovered = true
			}
			gate := l.areaGate
			l.mu.Unlock()
			if lose {
				if gate != nil {
					select {
					case <-gate:
					case <-r.Context().Done():
						return
					}
				}
				w.WriteHeader(http.StatusBadGateway)
				return
			}
		}
	}
	for name, values := range response.Header {
		w.Header()[name] = values
	}
	w.WriteHeader(response.StatusCode)
	_, _ = io.Copy(w, response.Body)
}

func (l *zcListener) connect(w http.ResponseWriter, r *http.Request) {
	headers := r.Header.Clone()
	if l.single {
		headers.Set("X-Host-Capabilities", "hostBindingV1, mountV1, desktopWaitV1, remoteQuestionsV1, areaChangeV1")
	}
	if l.legacyWait {
		headers.Set("X-Host-Capabilities", "hostBindingV1, mountV1, desktopWaitV1, batchSyncV1")
	}
	for name := range headers {
		if name == "Upgrade" || name == "Connection" || strings.HasPrefix(name, "Sec-Websocket-") {
			headers.Del(name)
		}
	}
	controller, refused, err := websocket.DefaultDialer.Dial(strings.Replace(l.upstream, "http", "ws", 1)+r.RequestURI, headers)
	if err != nil {
		if refused != nil {
			w.WriteHeader(refused.StatusCode)
			_, _ = io.Copy(w, refused.Body)
		}
		return
	}
	upgrader := websocket.Upgrader{}
	desktop, err := upgrader.Upgrade(w, r, nil)
	if err != nil {
		_ = controller.Close()
		return
	}
	line := &zcEnds{desktop: desktop, controller: controller}
	l.mu.Lock()
	l.line = line
	l.opened++
	l.mu.Unlock()
	go l.pass(line, true)
	l.pass(line, false)
}

func (l *zcListener) pass(line *zcEnds, fromDesktop bool) {
	defer line.end()
	from := line.controller
	if fromDesktop {
		from = line.desktop
	}
	for {
		_, raw, err := from.ReadMessage()
		if err != nil {
			return
		}
		word := zcWord{desktop: fromDesktop, at: time.Now(), raw: raw}
		_ = json.Unmarshal(raw, &word.hostFrame)
		if !fromDesktop && l.change != nil {
			if raw = l.change(word); raw == nil {
				continue
			}
		}
		l.mu.Lock()
		if fromDesktop {
			l.said = append(l.said, string(raw))
		}
		l.words = append(l.words, word)
		l.mu.Unlock()
		if line.send(!fromDesktop, raw) != nil {
			return
		}
	}
}

// cut breaks the current connection for both sides, without a goodbye.
func (l *zcListener) cut() {
	l.mu.Lock()
	line := l.line
	l.mu.Unlock()
	if line != nil {
		line.end()
	}
}

// find returns the messages of one kind so far.
func (l *zcListener) find(desktop bool, kind string, match func(zcWord) bool) (found []zcWord) {
	l.mu.Lock()
	defer l.mu.Unlock()
	for _, word := range l.words {
		if word.desktop == desktop && word.Type == kind && (match == nil || match(word)) {
			found = append(found, word)
		}
	}
	return found
}

// repeat sends an old message once more, with the given changes.
func (l *zcListener) repeat(t *testing.T, word zcWord, with map[string]any) {
	t.Helper()
	var fields map[string]any
	if json.Unmarshal(word.raw, &fields) != nil {
		t.Fatal("unreadable message")
	}
	for name, value := range with {
		fields[name] = value
	}
	raw, _ := json.Marshal(fields)
	l.mu.Lock()
	line := l.line
	l.mu.Unlock()
	if err := line.send(!word.desktop, raw); err != nil {
		t.Fatal(err)
	}
}

// zcOpen is what the controller holds for the one desktop at this moment.
type zcOpen struct {
	host   *Peer
	mounts map[string]*mount // By folder.
	routes int
}

func zcLook(t *testing.T, app *Server) zcOpen {
	t.Helper()
	app.mu.Lock()
	defer app.mu.Unlock()
	open := zcOpen{mounts: map[string]*mount{}}
	for _, p := range app.peers {
		if p.computer == "" {
			continue // A phone.
		}
		if open.host != nil {
			t.Fatal("more than one connection at once")
		}
		open.host = p
		for _, slot := range p.mounts {
			if slot.current != nil {
				open.mounts[slot.current.route.Path] = slot.current
			}
		}
	}
	for _, owner := range app.owners {
		if owner != open.host {
			t.Fatal("a chat belongs to another connection")
		}
		open.routes++
	}
	return open
}

func zcUntil(t *testing.T, what string, done func() bool) {
	t.Helper()
	for end := time.Now().Add(20 * time.Second); time.Now().Before(end); time.Sleep(5 * time.Millisecond) {
		if done() {
			return
		}
	}
	t.Fatal("did not happen: ", what)
}

// zcPhone is one viewer. It keeps what it has read last of each chat, like a page does.
type zcPhone struct {
	app       *Server
	conn      *websocket.Conn
	answers   map[string]Frame
	revisions map[string]string
}

func zcChat(status zcWord) string { return Scope(status.WorkspacePath, status.ChatArea) }

// ask sends one request about the chat of a status.
func (p *zcPhone) ask(t *testing.T, chat zcWord, epoch string, op map[string]any) string {
	t.Helper()
	f := Frame{Type: "queue.request", ComputerID: chat.ComputerID, WorkspacePath: chat.WorkspacePath, ChatArea: chat.ChatArea,
		ConversationID: chat.ConversationID, Target: chat.Target, TargetVersion: chat.TargetVersion, Epoch: epoch, CSRF: "csrf", RequestID: ID(),
		ViewRevision: p.revisions[zcChat(chat)]}
	if id, answer := op["question"].(string); answer {
		f.Type, f.QuestionID, f.Selections = "question.answer", id, []QuestionChoice{{Selected: []int{0}}}
	} else {
		f.Queue, _ = json.Marshal(op)
	}
	zcSend(t, p.conn, f)
	return f.RequestID
}

// answer waits for the reply to exactly this request. The replies to others may arrive first.
func (p *zcPhone) answer(t *testing.T, id string) Frame {
	t.Helper()
	for {
		if f, ok := p.answers[id]; ok {
			delete(p.answers, id)
			if f.ViewRevision != "" {
				p.revisions[Scope(f.WorkspacePath, f.ChatArea)] = f.ViewRevision
			}
			return f
		}
		var f Frame
		if err := p.conn.SetReadDeadline(time.Now().Add(8 * time.Second)); err != nil {
			t.Fatal(err)
		}
		if err := p.conn.ReadJSON(&f); err != nil {
			t.Fatal("no answer for the phone", err)
		}
		if f.RequestID != "" {
			p.answers[f.RequestID] = f
		}
	}
}

func (p *zcPhone) do(t *testing.T, chat zcWord, epoch string, op map[string]any) (out struct {
	Snapshot struct {
		QueueID string
		Version int64
	}
	Receipt      struct{ ItemID string }
	ItemRevision int64
}) {
	t.Helper()
	f := p.answer(t, p.ask(t, chat, epoch, op))
	if f.Code != "" {
		t.Fatal("the phone was refused", op["op"], f.Type, f.Code)
	}
	if f.Queue != nil && json.Unmarshal(f.Queue, &out) != nil {
		t.Fatal("unreadable answer")
	}
	return out
}

func TestZoneCodeProjects(t *testing.T) {
	const all, shared = 10, 3
	app, server, _ := fixture(t)
	wire := zcListen(t, server)
	wire.single = true // Keep the original single-frame replay and remount checks.
	d := zcStartDesktop(t, wire.server.Listener.Addr().(*net.TCPAddr).Port, "remote::hub::tests::controller::controller_connection")
	projects := d.do(t, "start", map[string]any{"root": t.TempDir(), "projects": all}).Projects
	d.until(t, "online")
	counts := map[string]int{}
	work := func(kind string, project int, parallel bool) zcSeen {
		t.Helper()
		return d.do(t, kind, map[string]any{"project": project, "parallel": parallel})
	}
	opened := func(what string, folders int) (open zcOpen) {
		t.Helper()
		zcUntil(t, what, func() bool {
			open = zcLook(t, app)
			return len(open.mounts) == folders && open.routes == 2*folders
		})
		return open
	}
	// chat is the last registered state of one chat.
	chat := func(project int, area string) zcWord {
		t.Helper()
		said := wire.find(true, "workspace.status", func(w zcWord) bool {
			return w.WorkspacePath == projects[project].Path && w.ChatArea == area && w.RemoteQueueV1
		})
		if len(said) == 0 {
			t.Fatal("this chat was never registered")
		}
		return said[len(said)-1]
	}

	// D02: ten projects are open and three are granted, each by its own confirmation.
	zcUntil(t, "the lists of the account", func() bool { return d.do(t, "look", nil).Checked })
	for n := range shared {
		if seen := work("authorize", n, false); seen.Problem != "" {
			t.Fatal("the folder was not granted", seen.Problem)
		}
	}
	open := opened("three open folders", shared)
	for range 4 {
		if seen := d.act(t, "refresh"); seen.Problem != "" || !slices.Equal(seen.Open, []bool{true, true, true, false, false, false, false, false, false, false}) {
			t.Fatal("looking at the state has changed it", seen.Problem, seen.Open)
		}
		d.act(t, "wake")
	}
	phones := [2]*zcPhone{}
	for i := range phones {
		phones[i] = &zcPhone{app, dial(t, server, ""), map[string]Frame{}, map[string]string{}}
	}
	// Two phones read all six chats at once. Everybody gets the chat they asked for.
	asked := map[string]zcWord{}
	order := [2][]string{}
	for i, phone := range phones {
		for n := range shared {
			for _, area := range []string{"main", "parallel"} {
				target := chat(n, area)
				id := phone.ask(t, target, open.host.epoch, map[string]any{"op": "read"})
				asked[id], order[i] = target, append(order[i], id)
			}
		}
	}
	for i, phone := range phones {
		for _, id := range order[i] {
			f := phone.answer(t, id)
			if f.Type != "queue.result" || f.Code != "" || f.WorkspacePath != asked[id].WorkspacePath || f.Target != asked[id].Target {
				t.Fatal("wrong or missing answer", f.Type, f.Code)
			}
			counts["reads"]++
		}
	}
	if now := opened("three open folders", shared); now.host != open.host || len(wire.find(true, "workspace.attach", nil)) != shared {
		t.Fatal("reading has opened something")
	}
	counts["folders"], counts["chats"] = len(open.mounts), open.routes

	// D04: a phone is editing a message in B while A is closed and opened again.
	writer, reader := phones[0], phones[1]
	b := chat(1, "main")
	queue := writer.do(t, b, open.host.epoch, map[string]any{"op": "read"}).Snapshot
	writer.do(t, b, open.host.epoch, map[string]any{"op": "pause", "queueId": queue.QueueID, "queueVersion": queue.Version})
	item := writer.do(t, b, open.host.epoch, map[string]any{"op": "submit", "queueId": queue.QueueID, "submissionId": ID(), "draftRevision": 1, "prompt": "first"}).Receipt.ItemID
	edit := writer.do(t, b, open.host.epoch, map[string]any{"op": "begin", "queueId": queue.QueueID, "itemId": item, "itemRevision": 1}).ItemRevision
	before := chat(0, "main")
	pathA, pathB := projects[0].Path, projects[1].Path
	mountA := func(w zcWord) bool { return w.BindingID == before.BindingID && w.MountID == before.MountID }
	work("close", 0, false)
	closed := opened("A closed", shared-1)
	if closed.host != open.host || closed.mounts[pathA] != nil || closed.mounts[pathB] != open.mounts[pathB] {
		t.Fatal("closing A has touched something else")
	}
	work("reopen", 0, false)
	again := opened("A open again", shared)
	if again.host != open.host || again.mounts[pathB] != open.mounts[pathB] || again.mounts[pathA].MountID != "2" {
		t.Fatal("A was not opened again on its own")
	}
	first := wire.find(true, "workspace.status", func(w zcWord) bool { return w.BindingID == before.BindingID && w.MountID == "2" })[0]
	zcUntil(t, "an answer to the first status after opening again", func() bool {
		return len(wire.find(false, "queue.registered", func(w zcWord) bool { return w.RequestID == first.RequestID })) == 1
	})
	counts["reopened"]++
	// Everything of the first opening arrives once more. The controller refuses the desktop's own words, and the desktop
	// does not react to those of the controller.
	stale := func() int {
		return len(wire.find(false, "error", func(w zcWord) bool { return w.Code == "STALE_MOUNT" && mountA(w) })) +
			len(wire.find(false, "workspace.attached", func(w zcWord) bool { return w.Code == "STALE_MOUNT" && mountA(w) })) +
			len(wire.find(false, "workspace.detached", func(w zcWord) bool { return w.Code == "STALE_MOUNT" && mountA(w) }))
	}
	for _, kind := range []string{"workspace.status", "workspace.attach", "workspace.detach", "queue.reply"} {
		old := wire.find(true, kind, mountA)
		change := map[string]any{}
		if kind == "workspace.status" {
			change = map[string]any{"seq": 9000, "requestId": ID()}
		}
		wire.repeat(t, old[len(old)-1], change)
		counts["lateWords"]++
	}
	zcUntil(t, "refused late words", func() bool { return stale() == counts["lateWords"] })
	replies := len(wire.find(true, "queue.reply", nil))
	for _, kind := range []string{"workspace.attached", "queue.registered", "queue.request", "workspace.detached"} {
		old := wire.find(false, kind, mountA)
		change := map[string]any{}
		if kind == "queue.request" {
			change = map[string]any{"requestId": ID(), "deadline": NowMS() + 20000}
		}
		wire.repeat(t, old[0], change)
		counts["lateAnswers"]++
	}
	// The page of the reader still shows the first opening.
	page := reader.ask(t, before, open.host.epoch, map[string]any{"op": "pause", "queueId": strings.Repeat("a", 64), "queueVersion": 1})
	if f := reader.answer(t, page); f.Code != "STALE_TARGET" {
		t.Fatal("an old page was still allowed to write", f.Code)
	}
	reader.do(t, chat(0, "main"), open.host.epoch, map[string]any{"op": "read"})
	if len(wire.find(true, "queue.reply", nil)) != replies+1 {
		t.Fatal("the desktop has answered a request for the first opening")
	}
	saved := writer.do(t, b, open.host.epoch, map[string]any{"op": "save", "queueId": queue.QueueID, "itemId": item, "itemRevision": edit, "prompt": "changed"})
	if saved.ItemRevision != edit+1 {
		t.Fatal("the message in B was not saved")
	}
	counts["edits"]++
	if now := opened("both open", shared); now.host != open.host || now.mounts[pathA] != again.mounts[pathA] || now.mounts[pathB] != open.mounts[pathB] {
		t.Fatal("a late message has changed an opening")
	}

	// D05: B/main stays paused, B/parallel runs while C waits and A is revoked.
	activeB := chat(1, "parallel")
	work("finish", 1, true)
	parallelQueue := writer.do(t, activeB, open.host.epoch, map[string]any{"op": "read"}).Snapshot
	writer.do(t, activeB, open.host.epoch, map[string]any{"op": "submit", "queueId": parallelQueue.QueueID, "submissionId": ID(), "draftRevision": 1, "prompt": "parallel"})
	zcUntil(t, "B running", func() bool { return len(chat(1, "parallel").Questions) == 1 })
	runB := chat(1, "parallel").RunID
	c := chat(2, "main")
	work("finish", 2, false)
	queue = writer.do(t, c, open.host.epoch, map[string]any{"op": "read"}).Snapshot
	writer.do(t, c, open.host.epoch, map[string]any{"op": "submit", "queueId": queue.QueueID, "submissionId": ID(), "draftRevision": 1, "prompt": "work"})
	run, question := "", ""
	zcUntil(t, "a shared ordinary question in C", func() bool {
		if status := chat(2, "main"); status.WaitReason == "" && len(status.Questions) == 1 && !status.WaitingApproval {
			run, question = status.RunID, status.Questions[0].ID
		}
		return run != "" && imageDigest.MatchString(question)
	})
	if seen := work("revoke", 0, false); seen.Problem != "" || seen.Open[0] && zcLook(t, app).mounts[pathA] != nil {
		t.Fatal("the grant was not withdrawn", seen.Problem)
	}
	opened("A withdrawn", shared-1)
	gone := reader.ask(t, first, open.host.epoch, map[string]any{"op": "read"})
	if f := reader.answer(t, gone); f.Type != "error" || f.Code == "" {
		t.Fatal("a withdrawn folder still answers", f.Type, f.Code)
	}
	counts["withdrawn"]++
	answerID := writer.ask(t, c, open.host.epoch, map[string]any{"question": question})
	ack := writer.answer(t, answerID)
	if ack.Type != "question.answered" || ack.QuestionID != question || ack.Code != "" || ack.Epoch != open.host.epoch || ack.TargetVersion != c.TargetVersion || ack.Target != c.Target {
		t.Fatal("C's ordinary answer was not confirmed", ack.Type, ack.Code)
	}
	if len(wire.find(false, "question.answer", nil)) != 1 {
		t.Fatal("ordinary question delivered more than once")
	}
	counts["answered"]++
	zcUntil(t, "a saved result", func() bool {
		return len(wire.find(false, "queue.saved", nil)) == 1 && d.do(t, "tasks", nil).Tasks[2][0].Unsaved == 0
	})
	counts["results"]++
	if runB == "" || chat(1, "parallel").RunID != runB {
		t.Fatal("revoking A interrupted B")
	}
	d.do(t, "answer", map[string]any{"project": 1, "parallel": true, "runId": runB})
	zcUntil(t, "B finished on its original run", func() bool {
		return len(wire.find(false, "queue.saved", nil)) == 2 && d.do(t, "tasks", nil).Tasks[1][1].Unsaved == 0
	})
	counts["results"]++
	if seen := work("authorize", 0, false); seen.Problem != "" {
		t.Fatal("the folder was not granted again", seen.Problem)
	}
	regained := opened("A granted again", shared)
	if regained.host != open.host || regained.mounts[pathA].OwnerRevision <= again.mounts[pathA].OwnerRevision {
		t.Fatal("the new grant is not a new one")
	}

	// D11: reject a local conflict, switch main, move its old conversation to
	// parallel, then reset main. Lose the first committed reply, not the write.
	waitSlot := func(area string, version int64) zcWord {
		t.Helper()
		var status zcWord
		zcUntil(t, "a confirmed selection in "+area, func() bool {
			status = chat(0, area)
			return status.TargetVersion == version && len(wire.find(false, "queue.registered", func(w zcWord) bool { return w.RequestID == status.RequestID })) == 1
		})
		return status
	}
	oldMain, oldParallel := chat(0, "main"), chat(0, "parallel")
	initial := writer.do(t, oldMain, open.host.epoch, map[string]any{"op": "read"}).Snapshot
	work("reject-busy-slot", 0, false)
	wire.mu.Lock()
	wire.loseArea = true
	wire.mu.Unlock()
	work("switch", 0, false)
	writer.do(t, oldParallel, open.host.epoch, map[string]any{"op": "read"})
	main := waitSlot("main", oldMain.TargetVersion+1)
	wire.mu.Lock()
	queried := wire.recovered
	wire.mu.Unlock()
	if !queried {
		t.Fatal("lost selection not recovered by its change ID")
	}
	pause := map[string]any{"op": "pause", "queueId": initial.QueueID, "queueVersion": initial.Version}
	refuse := func(slot zcWord) {
		t.Helper()
		if f := writer.answer(t, writer.ask(t, slot, open.host.epoch, pause)); f.Code != "STALE_TARGET" {
			t.Fatal("old slot or viewer accepted", f.Type, f.Code)
		}
		counts["staleSlots"]++
	}
	refuse(oldMain)
	refuse(main) // new target, but the old read proof
	current := writer.do(t, main, open.host.epoch, map[string]any{"op": "read"}).Snapshot
	if current.QueueID == initial.QueueID {
		t.Fatal("switch kept old queue identity")
	}
	work("move-original", 0, true)
	parallel := waitSlot("parallel", oldParallel.TargetVersion+1)
	refuse(oldParallel)
	refuse(parallel)
	refuse(oldMain)
	writer.do(t, parallel, open.host.epoch, map[string]any{"op": "read"})
	// A second reset overtakes the first, whose reply is still in transit.
	// Reads of the sibling and B must finish before we release that reply.
	gate := make(chan struct{})
	var once sync.Once
	release := func() { once.Do(func() { close(gate) }) }
	defer release()
	wire.mu.Lock()
	wire.loseArea, wire.areaGate = true, gate
	wire.mu.Unlock()
	work("reset", 0, false)
	zcUntil(t, "first reset committed", func() bool { wire.mu.Lock(); defer wire.mu.Unlock(); return !wire.loseArea })
	writer.do(t, parallel, open.host.epoch, map[string]any{"op": "read"})
	writer.do(t, b, open.host.epoch, map[string]any{"op": "read"})
	work("reset", 0, false)
	release()
	reset := waitSlot("main", main.TargetVersion+2)
	if len(wire.find(true, "workspace.status", func(w zcWord) bool {
		return w.WorkspacePath == pathA && w.ChatArea == "main" && w.TargetVersion == main.TargetVersion+1
	})) != 0 {
		t.Fatal("intermediate target was published")
	}
	refuse(main)
	writer.do(t, reset, open.host.epoch, map[string]any{"op": "read"})
	if observed := opened("same binding after selection", shared); observed.host != open.host || observed.mounts[pathA] != regained.mounts[pathA] {
		t.Fatal("a local selection re-opened the host or mount")
	}
	counts["recoveredSlot"]++

	// The connection breaks. Everything opens again on the next one, and the paused queue of B waits for the user.
	wire.cut()
	var next zcOpen
	zcUntil(t, "another connection", func() bool {
		next = zcLook(t, app)
		return next.host != nil && next.host != open.host && len(next.mounts) == shared && next.routes == 2*shared
	})
	if d.do(t, "tasks", nil).Tasks[1][0].Inputs != 0 {
		t.Fatal("a new connection has started a paused task")
	}
	if seen := work("continue", 1, false); seen.Problem != "" {
		t.Fatal("the queue did not go on", seen.Problem)
	}
	counts["continued"]++
	zcUntil(t, "one input", func() bool { return d.do(t, "tasks", nil).Tasks[1][0].Inputs == 1 })
	for n, tasks := range d.do(t, "tasks", nil).Tasks {
		for area, task := range tasks {
			if want := map[bool]int{true: 1}[n == 1 || n == 2 && area == 0]; task.Inputs != want {
				t.Fatal("a task reached the wrong project", n, area, task.Inputs)
			}
			counts["inputs"] += task.Inputs
		}
	}
	if took := d.quit(t); took > 2*time.Second {
		t.Fatal("the application waited for its end", took)
	}
	zcUntil(t, "an end of the connection", func() bool { return zcLook(t, app).host == nil })

	// Whichever project speaks, the numbers of a connection are in order on the wire, and none was ever refused.
	epoch, seq := "", int64(0)
	for _, w := range wire.find(true, "workspace.status", nil) {
		if w.Epoch != epoch {
			epoch, seq = w.Epoch, 0
		}
		if seq++; w.Seq != seq {
			t.Fatal("a status overtook another one", w.Seq, seq)
		}
	}
	if len(wire.find(false, "error", func(w zcWord) bool { return w.Code != "STALE_MOUNT" })) != 0 {
		t.Fatal("the controller has refused a message")
	}
	// Nobody has learnt that there are other projects, in no request and in no message.
	wire.mu.Lock()
	said := strings.Join(wire.said, "\n")
	counts["connections"] = wire.opened
	wire.mu.Unlock()
	for _, project := range projects[shared:] {
		for _, name := range []string{project.ID, project.Path, project.Parallel} {
			if name == "" {
				t.Fatal("unnamed project")
			}
			counts["mentions"] += strings.Count(said, name)
		}
		counts["unshared"]++
	}
	app.store.View(func(st State) {
		for _, ws := range st.Workspaces {
			if slices.ContainsFunc(projects[shared:], func(p zcProject) bool { return p.Path == ws.Path }) {
				counts["mentions"]++
			}
		}
		counts["direct"] = len(st.Commands)
	})
	zcEvidence(t, "passed", counts)
}

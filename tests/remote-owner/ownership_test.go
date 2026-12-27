// This test is compiled into an isolated copy of the control test package via go test -overlay.
// The first scenarios use two earlier clients: both product labels are local to the test, and the controller sees two
// normal machine connections. The last one uses two products that prove who they are.
package control

import (
	"encoding/json"
	"net/http/httptest"
	"strings"
	"testing"

	"github.com/gorilla/websocket"
)

const zcPath = "file:///fixture/zonecode-owner"

// zcPeer tracks a single test socket, not a persistent product identity.
type zcPeer struct {
	name   string
	conn   *websocket.Conn
	epoch  string
	seq    int64
	closed bool
}

// zcRoute creates the two stable channel identities under one canonical machine/root pair.
func zcRoute(area string) Frame {
	conversation := "main"
	if area == "parallel" {
		conversation = "parallel-original"
	}
	return zcRouteFor(zcPath, area, conversation, 1)
}

// zcFixture creates a new in-memory controller and uses its normal directory registration API.
func zcFixture(t *testing.T) (*Server, *httptest.Server) {
	t.Helper()
	app, server, _ := fixture(t)
	for _, area := range []string{"main", "parallel"} {
		zcBind(t, server, zcRoute(area))
	}
	return app, server
}

// zcConnect consumes the ordinary hello through the controller's loopback test client.
func zcConnect(t *testing.T, server *httptest.Server, name string) *zcPeer {
	t.Helper()
	return &zcPeer{name: name, conn: dial(t, server, "a")}
}

// status builds a distinct registration request without changing the existing binding.
func (p *zcPeer) status(area string) Frame {
	p.seq++
	r := zcRoute(area)
	r.Type, r.Seq, r.RemoteQueueV1, r.Ready = "workspace.status", p.seq, true, true
	return r
}

// admitted validates the precise registration reply and pins the connection epoch for both areas.
func (p *zcPeer) admitted(t *testing.T, request Frame) bool {
	t.Helper()
	f := zcRead(t, p.conn)
	if f.RequestID != request.RequestID || f.ComputerID != request.ComputerID || f.WorkspacePath != zcPath ||
		f.ChatArea != request.ChatArea || f.ConversationID != request.ConversationID {
		t.Fatalf("%s: wrong registration reply (%s / %s)", p.name, f.Type, f.Code)
	}
	if f.Type == "error" && f.Code == "RECEIVER_CONFLICT" {
		return false
	}
	if f.Type != "queue.registered" || f.Target != request.Target || f.TargetVersion != request.TargetVersion ||
		f.Epoch == "" || (p.epoch != "" && f.Epoch != p.epoch) {
		t.Fatalf("%s: unexpected registration (%s / %s)", p.name, f.Type, f.Code)
	}
	p.epoch = f.Epoch
	return true
}

// claim checks a positive or negative registration, also serving as an ordered socket barrier.
func (p *zcPeer) claim(t *testing.T, area string, want bool) {
	t.Helper()
	request := p.status(area)
	zcSend(t, p.conn, request)
	if p.admitted(t, request) != want {
		t.Fatalf("%s %s admission: expected %t", p.name, area, want)
	}
}

// zcSubmit creates a synthetic queue operation. No compiler, model or actual CLI receives the prompt.
func zcSubmit(area, epoch string) Frame {
	f := zcRoute(area)
	f.Type, f.Epoch, f.CSRF = "queue.request", epoch, "csrf"
	f.Queue = json.RawMessage(`{"op":"submit","queueId":"` + strings.Repeat("a", 64) +
		`","submissionId":"` + ID() + `","prompt":"fixture-` + area + `","draftRevision":1}`)
	return f
}

// zcSender pins both fixture routes to an independently approved live connection.
// A status response from a competing peer must never change this approval.
type zcSender struct {
	viewer *websocket.Conn
	owner  *zcPeer
}

// submit refuses an unproven directory or a replacement connection before writing to the socket.
// The fixture can pin a known peer, but an earlier client cannot prove its product after a reconnect.
func (s zcSender) submit(t *testing.T, request Frame) bool {
	t.Helper()
	if s.owner == nil || s.owner.closed || s.owner.epoch == "" || request.Epoch != s.owner.epoch {
		return false
	}
	if request.ChatArea != "main" && request.ChatArea != "parallel" {
		return false
	}
	expected := zcRoute(request.ChatArea)
	expected.Epoch = s.owner.epoch
	if queueRouteOf(request) != queueRouteOf(expected) {
		return false
	}
	zcSend(t, s.viewer, request)
	return true
}

// zcVerifyDelivery checks both recipients and returns the sender pinned to this live owner.
func zcVerifyDelivery(t *testing.T, app *Server, server *httptest.Server, owner, other *zcPeer) zcSender {
	t.Helper()
	sender := zcSender{viewer: dial(t, server, ""), owner: owner}
	counts := map[string]int{"main": 0, "parallel": 0, "blocked": 0, "wrongRecipient": 0}
	for _, area := range []string{"main", "parallel"} {
		request := zcSubmit(area, owner.epoch)
		key := Scope(request.ComputerID, zcPath, area, request.ConversationID)
		app.mu.Lock()
		peer := app.owners[key]
		app.mu.Unlock()
		if peer == nil || peer.epoch != owner.epoch {
			t.Fatalf("%s did not own %s", owner.name, area)
		}
		wrongArea := request
		wrongArea.ChatArea = map[string]string{"main": "parallel", "parallel": "main"}[area]
		wrongVersion, wrongTarget, wrongConversation := request, request, request
		wrongVersion.TargetVersion++
		wrongTarget.Target = zcRoute(wrongArea.ChatArea).Target
		wrongConversation.ConversationID = zcRoute(wrongArea.ChatArea).ConversationID
		for _, invalid := range []Frame{wrongArea, wrongVersion, wrongTarget, wrongConversation} {
			if sender.submit(t, invalid) {
				t.Fatalf("%s: inconsistent route reached socket", area)
			}
			counts["blocked"]++
		}
		if !sender.submit(t, request) {
			t.Fatalf("%s: expected only the exact owner route to pass", area)
		}
		forward := zcRead(t, owner.conn)
		if forward.Type != "queue.request" || forward.RequestID != request.RequestID || queueRouteOf(forward) != queueRouteOf(request) {
			t.Fatalf("%s: wrong recipient or route", area)
		}
		var sent, got queueIntent
		if json.Unmarshal(request.Queue, &sent) != nil || json.Unmarshal(forward.Queue, &got) != nil ||
			got.Op != "submit" || got.SubmissionID != sent.SubmissionID || got.Prompt != sent.Prompt {
			t.Fatalf("%s: mismatched queue operation", area)
		}
		// Record transport reception only, not a fake successful queue write.
		forward.Type, forward.Code, forward.Queue = "queue.reply", "QUEUE_UNAVAILABLE", nil
		zcSend(t, owner.conn, forward)
		ack := zcRead(t, sender.viewer)
		if ack.Type != "queue.result" || ack.RequestID != request.RequestID || ack.Code != "QUEUE_UNAVAILABLE" {
			t.Fatalf("%s: synthetic rejection not correlated", area)
		}
		counts[area]++
	}
	// A status reply comes after earlier forwarded frames on each socket. No timeout-based negative proof.
	owner.claim(t, "main", true)
	other.claim(t, "parallel", false)
	app.store.View(func(s State) {
		if len(s.Commands) != 0 {
			t.Fatal("unexpected legacy task")
		}
	})
	t.Logf("main=%s parallel=%s submit=1+1 other=%s:RECEIVER_CONFLICT deliveries-to-other=0", owner.name, owner.name, other.name)
	zcEvidence(t, "passed", counts)
	return sender
}

// zcDisconnect waits for the server's close notification, sent after it has removed both owners.
func zcDisconnect(t *testing.T, server *httptest.Server, p *zcPeer) {
	t.Helper()
	watch := dial(t, server, "")
	p.closed = true
	if err := p.conn.Close(); err != nil {
		t.Fatal(err)
	}
	for {
		f := waitType(t, watch, "workspace.changed")
		if f["computerId"] == "a" && f["workspacePath"] == nil {
			return
		}
	}
}

// TestZoneCodeDirectoryOwnership tests two protocol peers against the real isolated controller.
func TestZoneCodeDirectoryOwnership(t *testing.T) {
	for _, order := range [][2]string{{"extension", "zonecode"}, {"zonecode", "extension"}} {
		t.Run(order[0]+"-first", func(t *testing.T) {
			app, server := zcFixture(t)
			first := zcConnect(t, server, order[0])
			first.claim(t, "main", true)
			second := zcConnect(t, server, order[1])
			// The sibling is still empty; an exact-channel lock alone would incorrectly admit this.
			second.claim(t, "parallel", false)
			first.claim(t, "parallel", true)
			second.claim(t, "main", false)
			zcVerifyDelivery(t, app, server, first, second)
		})
	}
	t.Run("simultaneous", func(t *testing.T) {
		app, server := zcFixture(t)
		a, b := zcConnect(t, server, "extension"), zcConnect(t, server, "zonecode")
		main, parallel := a.status("main"), b.status("parallel")
		start, written := make(chan struct{}), make(chan error, 2)
		for peer, request := range map[*zcPeer]Frame{a: main, b: parallel} {
			go func() {
				<-start
				written <- peer.conn.WriteJSON(request)
			}()
		}
		close(start)
		for range 2 {
			if err := <-written; err != nil {
				t.Fatal(err)
			}
		}
		mainWon, parallelWon := a.admitted(t, main), b.admitted(t, parallel)
		if mainWon == parallelWon {
			t.Fatal("expected one winner across two sibling channels")
		}
		if parallelWon {
			a, b = b, a
		}
		for _, area := range []string{"main", "parallel"} {
			a.claim(t, area, true)
			b.claim(t, area, false)
		}
		zcVerifyDelivery(t, app, server, a, b)
	})
	t.Run("reconnect", func(t *testing.T) {
		app, server := zcFixture(t)
		original := zcConnect(t, server, "extension")
		original.claim(t, "main", true)
		original.claim(t, "parallel", true)
		other := zcConnect(t, server, "zonecode")
		other.claim(t, "parallel", false)
		zcDisconnect(t, server, original)
		rebuilt := zcConnect(t, server, "extension")
		rebuilt.claim(t, "parallel", true)
		other.claim(t, "main", false)
		rebuilt.claim(t, "main", true)
		if original.epoch == rebuilt.epoch {
			t.Fatal("expected distinct connection epochs")
		}
		web := dial(t, server, "")
		staleRejected := 0
		for _, area := range []string{"main", "parallel"} {
			stale := zcSubmit(area, original.epoch)
			zcSend(t, web, stale)
			if reply := zcRead(t, web); reply.RequestID != stale.RequestID || reply.Type != "error" || reply.Code != "STALE_TARGET" {
				t.Fatalf("%s: expected old route rejection", area)
			}
			staleRejected++
		}
		t.Log("new epoch; previous epoch rejected on both areas: STALE_TARGET")
		sender := zcVerifyDelivery(t, app, server, rebuilt, other)
		// The epoch of a closed connection never becomes valid again, for either of these earlier clients.
		zcDisconnect(t, server, rebuilt)
		for _, area := range []string{"main", "parallel"} {
			for _, epoch := range []string{rebuilt.epoch, other.epoch} {
				if sender.submit(t, zcSubmit(area, epoch)) {
					t.Fatalf("unexpected dispatch for unproven %s ownership", area)
				}
			}
		}
		t.Run("competitor-first", func(t *testing.T) { zcEvidence(t, "passed", zcPersistentOwner(t)) })
	})
}

// zcPersistentOwner lets ZoneCode race for a folder while its owner, the extension, is offline. Both are verified
// products on one machine. Neither the order of connections nor a controller restart moves the folder; one explicit
// transfer does, for both areas, and the earlier owner then receives nothing.
func zcPersistentOwner(t *testing.T) map[string]int {
	l := newHostLab(newOwnershipLab(t, &memoryRepository{state: NewState()}))
	e, z := l.extension, l.zonecode
	e.enroll("", "")
	z.enroll("", "")
	_, err := l.relate(l.desktop, l.editor, true, nil)
	l.ok(err)
	e.change("", "authorize", zcPath, nil)
	counts := map[string]int{"staleRejected": 0, "competitor": 0, "original": 0, "blocked": 0, "writes": 0, "restart": 0, "transfer": 0, "oldOwner": 0}
	areas := []string{"main", "parallel"}
	route := func(p *labProduct, area string) Frame {
		f := labFrame(p, zcPath)
		if area == "parallel" { // Each product registers its own second conversation.
			f.ChatArea, f.ConversationID, f.Target = area, p.product, p.product+"-parallel"
		}
		return f
	}
	// admitted counts the areas a connection may receive for. It tries the registration first, as every client does, and
	// ZoneCode then opens the folder. After a refusal it still sends its status, like a client that ignores the answer.
	admitted := func(s *labSocket, p *labProduct) (n int) {
		t.Helper()
		if s.mounted() {
			if refused := s.attach(p, zcPath, nil); refused["code"] != "" {
				s.mounts = map[string]mountProof{zcPath: {refused["bindingId"].(string), int64(refused["ownerRevision"].(float64)), refused["mountId"].(string)}}
			}
		}
		for _, area := range areas {
			f, idle := route(p, area), false
			registration := map[string]any{"computerID": f.ComputerID, "workspacePath": zcPath, "chatArea": f.ChatArea, "conversationId": f.ConversationID,
				"target": f.Target, "targetVersion": f.TargetVersion, "directoryBinding": true, "confirmed": true}
			status, _ := l.send("POST", "/workspaces/ensure", p.headers(), registration)
			s.seq++
			f.Type, f.Seq, f.Ready, f.RemoteQueueV1, f.Generating = "workspace.status", s.seq, true, true, &idle
			l.ok(s.WriteJSON(s.host(f)))
			if s.wait("queue.registered", "error")["type"] == "queue.registered" {
				if status != 200 {
					t.Fatal("a refused registration still receives work", area)
				}
				n++
			}
		}
		return n
	}
	// prompt sends one synthetic task and returns the refusal, or the frame that reached a product.
	prompt := func(viewer *labSocket, p *labProduct, area, epoch string, receiver *labSocket) string {
		t.Helper()
		f := route(p, area)
		f.Type, f.Epoch, f.CSRF, f.Queue = "queue.request", epoch, "csrf", zcSubmit(area, epoch).Queue
		l.ok(viewer.WriteJSON(f))
		if receiver == nil {
			return viewer.wait("error", "queue.result")["code"].(string)
		}
		got := receiver.wait("queue.request")
		if got["requestId"] != f.RequestID || got["chatArea"] != area || got["computerId"] != p.computer {
			t.Fatal("another prompt reached this product", got)
		}
		return ""
	}
	first, rival := e.connect(), z.connect()
	if admitted(first, e) != 2 || admitted(rival, z) != 0 {
		t.Fatal("the recorded owner is not the only receiver")
	}
	l.ok(first.Close())
	online := func() bool {
		for _, w := range l.rows() {
			l.app.mu.Lock()
			peer := l.app.owners[Scope(w.ComputerID, w.Path, w.ChatArea, w.ConversationID)]
			l.app.mu.Unlock()
			if peer != nil {
				return true
			}
		}
		return false
	}
	l.eventually("the extension stayed online", func() bool { return !online() })
	counts["competitor"] = admitted(rival, z)
	second := e.connect()
	counts["original"] = admitted(second, e)
	viewer := l.browse()
	for _, area := range areas {
		if prompt(viewer, e, area, first.epoch, nil) == "STALE_TARGET" {
			counts["staleRejected"]++
		}
		for _, wrong := range []*labProduct{e, z} { // The rival's connection on the owner's route, and on a route of its own.
			if code := prompt(viewer, wrong, area, rival.epoch, nil); code == "STALE_TARGET" || code == "NOT_FOUND" {
				counts["blocked"]++
			}
		}
	}
	// Frames arrive in order, so an earlier prompt would be the first one here.
	for _, area := range areas {
		prompt(viewer, e, area, second.epoch, second)
	}

	l.reopen()
	l.serve()
	rival, second, viewer = z.connect(), e.connect(), l.browse()
	if admitted(rival, z) == 0 {
		counts["restart"] = admitted(second, e)
	}
	for _, area := range areas {
		prompt(viewer, e, area, second.epoch, second)
	}
	// Both prompts are on record. The extension says that it finished them, as its queue does when asked.
	second.run(labIdle)
	z.change("", "transfer", zcPath, nil)
	counts["transfer"] = admitted(rival, z)
	counts["oldOwner"] = admitted(second, e)
	for _, area := range areas {
		if prompt(viewer, e, area, second.epoch, nil) == "" {
			counts["writes"]++
		}
		prompt(viewer, z, area, rival.epoch, rival)
	}
	return counts
}

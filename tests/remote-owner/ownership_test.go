// This test is compiled into an isolated copy of the control test package via go test -overlay.
// Both product labels are local to the test. The controller sees two normal machine connections.
package control

import (
	"encoding/json"
	"net/http/httptest"
	"strings"
	"testing"
	"time"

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
	return Frame{ComputerID: "a", WorkspacePath: zcPath, ChatArea: area, ConversationID: conversation,
		Target: "target-" + area, TargetVersion: 1, RequestID: ID()}
}

// zcFixture creates a new in-memory controller and uses its normal directory registration API.
func zcFixture(t *testing.T) (*Server, *httptest.Server) {
	t.Helper()
	app, server, _ := fixture(t)
	for _, area := range []string{"main", "parallel"} {
		r := zcRoute(area)
		status, result := chatRequest(t, server.URL, "POST", "/workspaces/ensure", map[string]any{
			"computerID": r.ComputerID, "workspacePath": r.WorkspacePath, "chatArea": area,
			"conversationId": r.ConversationID, "target": r.Target, "targetVersion": r.TargetVersion,
			"directoryBinding": true, "confirmed": area == "main",
		})
		if status != 200 || result["ok"] != true {
			t.Fatalf("bind %s: HTTP %d", area, status)
		}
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

// zcSend writes one frame with a bounded deadline. No test traffic leaves the loopback fixture.
func zcSend(t *testing.T, conn *websocket.Conn, f Frame) {
	t.Helper()
	if err := conn.SetWriteDeadline(time.Now().Add(4 * time.Second)); err != nil {
		t.Fatal(err)
	}
	if err := conn.WriteJSON(f); err != nil {
		t.Fatal(err)
	}
}

// zcRead skips only viewer notifications. Unexpected deliveries, including duplicates, fail the test.
func zcRead(t *testing.T, conn *websocket.Conn) Frame {
	t.Helper()
	if err := conn.SetReadDeadline(time.Now().Add(4 * time.Second)); err != nil {
		t.Fatal(err)
	}
	for {
		var f Frame
		if err := conn.ReadJSON(&f); err != nil {
			t.Fatal(err)
		}
		if f.Type != "workspace.changed" {
			return f
		}
	}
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
// The fixture can pin a known peer, but the current protocol cannot prove its product after reconnect.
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
		for _, area := range []string{"main", "parallel"} {
			stale := zcSubmit(area, original.epoch)
			zcSend(t, web, stale)
			if reply := zcRead(t, web); reply.RequestID != stale.RequestID || reply.Type != "error" || reply.Code != "STALE_TARGET" {
				t.Fatalf("%s: expected old route rejection", area)
			}
		}
		t.Log("new epoch; previous epoch rejected on both areas: STALE_TARGET")
		sender := zcVerifyDelivery(t, app, server, rebuilt, other)
		// Probe the raw registration behavior only. It is not a reason to change directory ownership.
		zcDisconnect(t, server, rebuilt)
		attempt := other.status("parallel")
		zcSend(t, other.conn, attempt)
		registered := other.admitted(t, attempt)
		if registered {
			t.Log("GAP: competitor registered after owner disconnected; no persistent product reservation proven; no dispatch attempted")
			// Check whether the original host is now refused on its other area, without forwarding any work.
			originalReturn := zcConnect(t, server, "extension")
			originalReturn.claim(t, "main", false)
			t.Log("competitor-first: returning original refused on main; no explicit transfer")
		} else {
			t.Log("registration refused after owner disconnected; verify product binding before enabling dispatch")
		}
		// Neither the old epoch nor an acknowledgement from the other peer restores approval.
		for _, area := range []string{"main", "parallel"} {
			for _, epoch := range []string{rebuilt.epoch, other.epoch} {
				if sender.submit(t, zcSubmit(area, epoch)) {
					t.Fatalf("unexpected dispatch for unproven %s ownership", area)
				}
			}
		}
		other.claim(t, "parallel", registered)
		t.Log("fixture guard: unproven directory; main=blocked parallel=blocked writes=0")
	})
}

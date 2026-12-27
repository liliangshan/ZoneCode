// Test-only bridge between the native registration client and a real, isolated Workspace socket.
package control

import (
	"bufio"
	"encoding/json"
	"errors"
	"fmt"
	"net"
	"net/url"
	"testing"
	"time"

	"github.com/gorilla/websocket"
)

// zcFrame reads one server frame without rewriting the request ID, epoch or route.
func zcFrame(t *testing.T, conn *websocket.Conn) []byte {
	t.Helper()
	if err := conn.SetReadDeadline(time.Now().Add(4 * time.Second)); err != nil {
		t.Fatal(err)
	}
	kind, raw, err := conn.ReadMessage()
	if err != nil || kind != websocket.TextMessage || len(raw) > 16384 || !json.Valid(raw) {
		t.Fatal("missing or malformed controller frame", err)
	}
	return raw
}

// zcClosed checks server-side removal without opening a phone or browser observer.
func zcClosed(t *testing.T, app *Server) {
	t.Helper()
	deadline := time.Now().Add(3 * time.Second)
	for time.Now().Before(deadline) {
		app.mu.Lock()
		closed := len(app.peers) == 0 && len(app.owners) == 0
		app.mu.Unlock()
		if closed {
			return
		}
		time.Sleep(5 * time.Millisecond)
	}
	t.Fatal("controller did not release the original socket")
}

// TestZoneCodeReconnect supplies only transport. Rust creates the grants, validates the two
// greetings, re-reads the HTTP catalog and actively probes its queue without a mobile client.
func TestZoneCodeReconnect(t *testing.T) {
	app, server, _ := fixture(t)
	endpoint, err := url.Parse(server.URL)
	if err != nil || endpoint.Hostname() != "127.0.0.1" {
		t.Fatal("expected IPv4 loopback controller")
	}
	pipe, native := zcStartNative(t, endpoint, "runtime::tests::fifo::reconnect::desktop_without_phone")
	scanner := bufio.NewScanner(pipe)
	var conn *websocket.Conn
	var epoch string
	var opens, replaced, closes, attaches, statuses int
	var running []bool
	for scanner.Scan() {
		var frame Frame
		if err = json.Unmarshal(scanner.Bytes(), &frame); err != nil {
			t.Fatal(err)
		}
		var reply []byte
		switch frame.Type {
		case "open", "replace":
			previous := conn
			if (previous != nil) != (frame.Type == "replace") {
				t.Fatal("unexpected host socket")
			}
			conn = zcHostSocket(t, endpoint.Host, scanner.Bytes())
			reply = zcFrame(t, conn)
			epoch = zcMounted(t, reply, epoch)
			if previous == nil {
				opens++
				break
			}
			// The client left its old socket open, as after a change of network. The controller ends it by itself.
			if err = previous.SetReadDeadline(time.Now().Add(3 * time.Second)); err != nil {
				t.Fatal(err)
			}
			var timeout net.Error
			if _, _, err = previous.ReadMessage(); err == nil || errors.As(err, &timeout) && timeout.Timeout() {
				t.Fatal("the replaced connection stayed open")
			}
			app.mu.Lock()
			hosts, owners := len(app.hosts), len(app.owners)
			app.mu.Unlock()
			if hosts != 1 || owners != 0 {
				t.Fatal("the replaced connection kept a permission", hosts, owners)
			}
			replaced++
		case "workspace.attach":
			if conn == nil {
				t.Fatal("missing host socket")
			}
			reply = zcMount(t, conn, scanner.Bytes())
			attaches++
		case "close":
			if conn == nil || conn.Close() != nil {
				t.Fatal("invalid close")
			}
			conn = nil
			zcClosed(t, app)
			closes++
			reply = []byte(`{"closed":true}`)
		case "workspace.status":
			if conn == nil || !frame.RemoteQueueV1 || !frame.Ready || frame.RequestID == "" || frame.QueueVersion == nil || frame.SessionID == "" || frame.SessionID == frame.ConversationID {
				t.Fatal("invalid desktop heartbeat")
			}
			zcSend(t, conn, json.RawMessage(scanner.Bytes()))
			reply = zcFrame(t, conn)
			var ack Frame
			if json.Unmarshal(reply, &ack) != nil || ack.Type != "queue.registered" || ack.Epoch != epoch || ack.RequestID != frame.RequestID {
				t.Fatal("status was not acknowledged by the current socket", ack.Code)
			}
			app.store.View(func(st State) {
				ws := st.Workspaces[Scope("a", frame.WorkspacePath, frame.ChatArea, frame.ConversationID)]
				if ws.Running != frame.IsRunning || ws.Ready != frame.Ready || ws.Epoch != epoch || ws.Seq != frame.Seq || ws.SessionID != frame.SessionID || !ws.RemoteQueueV1 || ws.QueueVersion == nil || *ws.QueueVersion != *frame.QueueVersion {
					t.Fatal("controller state differs from the local execution")
				}
			})
			if frame.ChatArea == "main" {
				running = append(running, frame.IsRunning)
			} else if frame.ChatArea != "parallel" || frame.IsRunning {
				t.Fatal("unexpected parallel execution")
			}
			statuses++
		default:
			t.Fatal("unexpected operation; a viewer read or legacy dispatch is forbidden")
		}
		if _, err = fmt.Fprintf(pipe, "%s\n", reply); err != nil {
			t.Fatal(err)
		}
	}
	if err = scanner.Err(); err != nil {
		t.Fatal(err)
	}
	main, parallel := native.inputs(t)
	zcEvidence(t, "passed", map[string]int{"opens": opens, "replaced": replaced, "closes": closes, "attaches": attaches, "statuses": statuses, "inputs": main, "parallelInputs": parallel})
	if opens != 2 || replaced != 1 || closes != 2 || attaches != 3 || statuses != 8 || fmt.Sprint(running) != "[false false false true false false]" {
		t.Fatalf("unexpected socket counts: %d/%d/%d/%d/%d main=%v", opens, replaced, closes, attaches, statuses, running)
	}
	t.Log("desktop-only: hello=3 registrations=8 phoneReads=0; previous ACK rejected; pause retained; explicit resume=1; main idle/running/idle; parallel idle; open connection replaced without a probe")
}

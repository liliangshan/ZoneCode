// Test-only bridge between the native registration client and a real, isolated Workspace socket.
package control

import (
	"bufio"
	"bytes"
	"encoding/json"
	"fmt"
	"net"
	"net/http"
	"net/url"
	"os"
	"os/exec"
	"strings"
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
	listener, err := net.ListenTCP("tcp4", &net.TCPAddr{IP: net.IPv4(127, 0, 0, 1)})
	if err != nil {
		t.Fatal(err)
	}
	defer listener.Close()
	if err = listener.SetDeadline(time.Now().Add(15 * time.Second)); err != nil {
		t.Fatal(err)
	}
	cmd := exec.CommandContext(t.Context(), os.Getenv("ZONECODE_OFFICE_TEST_BINARY"), "--exact", "--ignored", "runtime::tests::fifo::reconnect::desktop_without_phone")
	cmd.Env = append(os.Environ(), "ZONECODE_OFFICE_TEST_PORT="+endpoint.Port(), fmt.Sprintf("ZONECODE_FRAME_PORT=%d", listener.Addr().(*net.TCPAddr).Port))
	var output bytes.Buffer
	cmd.Stdout, cmd.Stderr = &output, &output
	if err = cmd.Start(); err != nil {
		t.Fatal(err)
	}
	defer func() {
		if cmd.ProcessState == nil {
			_ = cmd.Process.Kill()
			_ = cmd.Wait()
		}
		if t.Failed() {
			t.Logf("native client: %s", output.String())
		}
	}()
	pipe, err := listener.AcceptTCP()
	if err != nil {
		t.Fatal(err)
	}
	defer pipe.Close()
	if err = pipe.SetDeadline(time.Now().Add(30 * time.Second)); err != nil {
		t.Fatal(err)
	}
	scanner := bufio.NewScanner(pipe)
	var conn *websocket.Conn
	var epoch string
	var opens, closes, statuses int
	var running []bool
	for scanner.Scan() {
		var frame Frame
		if err = json.Unmarshal(scanner.Bytes(), &frame); err != nil {
			t.Fatal(err)
		}
		var reply []byte
		switch frame.Type {
		case "open":
			if conn != nil {
				t.Fatal("overlapping host sockets")
			}
			headers := http.Header{}
			headers.Set("Authorization", "Bearer extension-token")
			headers.Set("X-Computer-ID", "a")
			headers.Set("X-Computer-Credential", "computer-secret")
			headers.Set("X-Computer-Version", "1")
			conn, _, err = websocket.DefaultDialer.Dial("ws://"+endpoint.Host+"/workspace/ws", headers)
			if err != nil {
				t.Fatal(err)
			}
			opened := conn
			t.Cleanup(func() { _ = opened.Close() })
			reply = zcFrame(t, conn)
			var hello Frame
			if json.Unmarshal(reply, &hello) != nil || hello.Type != "hello" || hello.Epoch == "" || hello.Epoch == epoch {
				t.Fatal("expected a new hello epoch")
			}
			epoch = hello.Epoch
			opens++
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
			if err = conn.WriteMessage(websocket.TextMessage, scanner.Bytes()); err != nil {
				t.Fatal(err)
			}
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
	if err = cmd.Wait(); err != nil || !strings.Contains(output.String(), "1 passed") {
		t.Fatal("native recovery failed", err)
	}
	if opens != 2 || closes != 2 || statuses != 7 || fmt.Sprint(running) != "[false false false true false]" {
		t.Fatalf("unexpected socket counts: %d/%d/%d main=%v", opens, closes, statuses, running)
	}
	t.Log("desktop-only: hello=2 registrations=7 phoneReads=0; previous ACK rejected; pause retained; explicit resume=1; main idle/running/idle; parallel idle")
}

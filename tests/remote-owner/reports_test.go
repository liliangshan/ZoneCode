// Isolated WebSocket and notification adapter for the native ZoneCode outbox. No production
// service, mobile device, sender account or installed extension participates in this test.
package control

import (
	"bufio"
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"net"
	"net/http"
	"net/http/httptest"
	"net/url"
	"os"
	"os/exec"
	"strings"
	"testing"
	"time"

	"github.com/gorilla/websocket"
)

// zcNotice records only the two user-visible strings from the loopback notification channel.
type zcNotice struct{ Title, Alert string }

// zcSetPush changes the disposable user's preference before the corresponding result is sent.
func zcSetPush(t *testing.T, app *Server, enabled bool) {
	t.Helper()
	alias, err := PushAliasForUserID("u")
	if err != nil {
		t.Fatal(err)
	}
	if err = app.store.Update(context.Background(), func(st *State) error {
		user := st.Users["u"]
		user.Push = &PushPreferences{Enabled: enabled, Alias: alias}
		st.Users["u"] = user
		return nil
	}); err != nil {
		t.Fatal(err)
	}
}

// zcReceive reads the next exact event. Do not skip unexpected notifications: doing so could
// mask duplicate foreground alerts when a lost receipt or legacy echo is presented again.
func zcReceive(t *testing.T, conn *websocket.Conn, kind string) ([]byte, Frame) {
	t.Helper()
	if err := conn.SetReadDeadline(time.Now().Add(3 * time.Second)); err != nil {
		t.Fatal(err)
	}
	for range 64 {
		_, raw, err := conn.ReadMessage()
		if err != nil {
			t.Fatalf("awaiting %s: %v", kind, err)
		}
		var msg Frame
		if len(raw) > 16384 || json.Unmarshal(raw, &msg) != nil {
			t.Fatal("invalid controller frame")
		}
		if msg.Type == kind {
			return raw, msg
		}
		if msg.Type != "workspace.changed" && msg.Type != "computer.changed" && msg.Type != "question.closed" {
			t.Fatalf("expected %s, received %s (%s)", kind, msg.Type, msg.Code)
		}
	}
	t.Fatal("unexpected controller traffic")
	return nil, Frame{}
}

// zcLegacy sends only a controller compatibility fixture. ZoneCode itself must never issue
// run.ended as a second notification path for a shared queue completion.
func zcLegacy(t *testing.T, owner *websocket.Conn, f Frame) {
	t.Helper()
	f.Type, f.QueueID, f.ItemID = "run.ended", "", ""
	if err := owner.WriteJSON(f); err != nil {
		t.Fatal(err)
	}
	_, ack := zcReceive(t, owner, "run.saved")
	if ack.RunID != f.RunID {
		t.Fatal("legacy ACK mismatch")
	}
}

// zcReadNotice asserts one correctly scoped foreground event. A legacy-first result can only
// enrich its original alert via queue.metadata, not create another run.completed notification.
func zcReadNotice(t *testing.T, viewer *websocket.Conn, f Frame, kind string, legacy bool) {
	t.Helper()
	_, notice := zcReceive(t, viewer, kind)
	if notice.RunID != f.RunID || notice.Status != f.Status || notice.ComputerID != f.ComputerID ||
		notice.WorkspacePath != f.WorkspacePath || notice.ChatArea != f.ChatArea || notice.ConversationID != f.ConversationID ||
		notice.Prompt != "" || notice.Result != "" || (!legacy && (notice.ItemID != f.ItemID || notice.QueueID != f.QueueID || notice.Target != f.Target || notice.TargetVersion != f.TargetVersion)) {
		t.Fatal("duplicate, private or mismatched foreground event")
	}
}

// TestZoneCodeReports runs the real controller and its opt-in push sender against a local HTTP
// sink. The Rust process owns every queue and outcome, including the run that ends offline.
func TestZoneCodeReports(t *testing.T) {
	alerts := make(chan zcNotice, 32)
	sink := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, req *http.Request) {
		var body struct{ Notification struct{ Android zcNotice } }
		if json.NewDecoder(req.Body).Decode(&body) != nil {
			t.Error("invalid notification")
			w.WriteHeader(400)
			return
		}
		select {
		case alerts <- body.Notification.Android:
		default:
			t.Error("unexpected additional notifications")
		}
		w.WriteHeader(http.StatusOK)
	}))
	defer sink.Close()
	sender, err := NewPushSender("fixture", "fixture")
	if err != nil {
		t.Fatal(err)
	}
	sender.endpoint = sink.URL
	app, server, _ := fixtureWithConfig(t, Config{PushSender: sender})
	endpoint, err := url.Parse(server.URL)
	if err != nil || endpoint.Hostname() != "127.0.0.1" {
		t.Fatal("expected loopback controller")
	}
	zcSetPush(t, app, true)
	viewer := dial(t, server, "")
	listener, err := net.ListenTCP("tcp4", &net.TCPAddr{IP: net.IPv4(127, 0, 0, 1)})
	if err != nil {
		t.Fatal(err)
	}
	defer listener.Close()
	if err = listener.SetDeadline(time.Now().Add(15 * time.Second)); err != nil {
		t.Fatal(err)
	}
	cmd := exec.CommandContext(t.Context(), os.Getenv("ZONECODE_OFFICE_TEST_BINARY"), "--exact", "--ignored", "runtime::tests::fifo::reports::controller_receipts")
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
			t.Logf("native assertions: %s", output.String())
		}
	}()
	pipe, err := listener.AcceptTCP()
	if err != nil {
		t.Fatal(err)
	}
	defer pipe.Close()
	if err = pipe.SetDeadline(time.Now().Add(40 * time.Second)); err != nil {
		t.Fatal(err)
	}
	scanner := bufio.NewScanner(pipe)
	var owner *websocket.Conn
	var epoch string
	var opens, closes, frames, pushes, notices int
	var lost Frame
	statuses := []string{"succeeded", "succeeded", "succeeded", "cancelled", "failed", "succeeded", "succeeded", "succeeded", "unknown"}
	seen := map[string]bool{}
	queues := map[string]string{}
	for scanner.Scan() {
		var f Frame
		if json.Unmarshal(scanner.Bytes(), &f) != nil {
			t.Fatal("invalid native frame")
		}
		var reply []byte
		switch f.Type {
		case "open":
			if owner != nil {
				t.Fatal("overlapping host sockets")
			}
			h := http.Header{"Authorization": {"Bearer extension-token"}, "X-Computer-Id": {"a"}, "X-Computer-Credential": {"computer-secret"}, "X-Computer-Version": {"1"}}
			owner, _, err = websocket.DefaultDialer.Dial("ws://"+endpoint.Host+"/workspace/ws", h)
			if err != nil {
				t.Fatal(err)
			}
			active := owner
			t.Cleanup(func() { _ = active.Close() })
			var hello Frame
			reply, hello = zcReceive(t, owner, "hello")
			if hello.Epoch == "" || hello.Epoch == epoch {
				t.Fatal("missing fresh epoch")
			}
			epoch = hello.Epoch
			opens++
		case "close":
			if owner == nil || owner.Close() != nil {
				t.Fatal("invalid disconnect")
			}
			owner = nil
			until := time.Now().Add(2 * time.Second)
			for {
				app.mu.Lock()
				gone := len(app.owners) == 0
				app.mu.Unlock()
				if gone {
					break
				}
				if time.Now().After(until) {
					t.Fatal("stale owner after disconnect")
				}
				time.Sleep(5 * time.Millisecond)
			}
			closes++
			reply = []byte(`{"closed":true}`)
		case "workspace.status":
			if owner == nil || !f.RemoteQueueV1 || !f.Ready {
				t.Fatal("unconfirmed workspace")
			}
			if err = owner.WriteMessage(websocket.TextMessage, scanner.Bytes()); err != nil {
				t.Fatal(err)
			}
			reply, _ = zcReceive(t, owner, "queue.registered")
		case "queue.ended":
			i := frames
			frames++
			if owner == nil || i >= len(statuses) || f.Status != statuses[i] || f.Epoch != epoch ||
				!queueIDPattern.MatchString(f.QueueID) || !questionIDPattern.MatchString(f.ItemID) || !questionIDPattern.MatchString(f.RunID) || f.OccurredAt <= 0 ||
				f.Prompt != "" || f.Result != "" || f.FinalReply != nil || f.SessionID != "" || f.Queue != nil || len(f.InputImageRefs) > 0 {
				t.Fatal("unexpected delivery metadata", i)
			}
			if (i == 2) != (f.ChatArea == "parallel") || (queues[f.ChatArea] != "" && queues[f.ChatArea] != f.QueueID) {
				t.Fatal("wrong queue or area")
			}
			queues[f.ChatArea] = f.QueueID
			if i == 5 {
				lost = f
			}
			if i == 6 && (opens != 2 || lost.Epoch == epoch || lost.RunID != f.RunID || lost.ItemID != f.ItemID || lost.OccurredAt != f.OccurredAt) {
				t.Fatal("reconnect did not retry original event first")
			}
			if seen[f.RunID] != (i == 6) {
				t.Fatal("unexpected duplicate execution")
			}
			seen[f.RunID] = true
			if i == 2 || i == 3 {
				zcSetPush(t, app, i == 3)
			}
			if i == 1 {
				zcLegacy(t, owner, f)
				zcReadNotice(t, viewer, f, "run.completed", true)
				notices++
			}
			if err = owner.WriteMessage(websocket.TextMessage, scanner.Bytes()); err != nil {
				t.Fatal(err)
			}
			var ack Frame
			reply, ack = zcReceive(t, owner, "queue.saved")
			if queueRouteOf(ack) != queueRouteOf(f) || ack.RunID != f.RunID || ack.QueueID != f.QueueID || ack.ItemID != f.ItemID || ack.Status != f.Status {
				t.Fatal("controller saved the wrong result")
			}
			if i == 0 {
				zcLegacy(t, owner, f)
			}
			if i == 1 {
				zcReadNotice(t, viewer, f, "queue.metadata", false)
			} else if i != 6 {
				zcReadNotice(t, viewer, f, "run.completed", false)
				notices++
			}
			app.store.View(func(st State) {
				ws := st.Workspaces[Scope(f.ComputerID, f.WorkspacePath, f.ChatArea, f.ConversationID)]
				if (i == 0 || i == 1 || i == 5) && (!ws.Running || ws.RunID == "" || ws.RunID == f.RunID) {
					t.Fatal("report displaced the next run")
				}
				if i == 4 && ws.Running {
					t.Fatal("failed turn did not hold the successor")
				}
				if len(st.RunLedger) != len(seen) || len(st.Commands) != 0 {
					t.Fatal("delivery was lost, duplicated or dispatched")
				}
			})
			if i != 2 && i != 6 {
				select {
				case msg := <-alerts:
					labels := map[string]string{"succeeded": "已完成", "failed": "失败", "cancelled": "已停止", "unknown": "待核对"}
					if !strings.Contains(msg.Alert, f.ItemID[:8]) || !strings.Contains(msg.Alert, "主工作区") || !strings.Contains(msg.Alert, labels[f.Status]) || strings.Contains(msg.Alert, "file://") || (f.Status == "unknown" && !strings.Contains(msg.Title, "待核对")) {
						t.Fatal("missing or mismatched push", i)
					}
					pushes++
				case <-time.After(2 * time.Second):
					t.Fatal("missing notification", i)
				}
			}
		default:
			t.Fatal("unexpected native send", f.Type)
		}
		if _, err = fmt.Fprintf(pipe, "%s\n", reply); err != nil {
			t.Fatal(err)
		}
	}
	if err = scanner.Err(); err != nil {
		t.Fatal(err)
	}
	if err = cmd.Wait(); err != nil || !strings.Contains(output.String(), "1 passed") {
		t.Fatal("native delivery assertions failed", err)
	}
	if frames != 9 || len(seen) != 8 || opens != 2 || closes != 2 || pushes != 7 || notices != 8 || len(queues) != 2 || queues["main"] == queues["parallel"] {
		t.Fatalf("unexpected result counts: frames=%d notices=%d pushes=%d", frames, notices, pushes)
	}
	select {
	case <-alerts:
		t.Fatal("duplicate or disabled push")
	case <-time.After(150 * time.Millisecond):
	}
	t.Logf("queue.ended=%d saved=%d unique=%d foreground=%d metadata=1 push=%d disabled=1; legacy before/after; ordered replay=2; direct commands=0", frames, frames, len(seen), notices, pushes)
}

// Isolated WebSocket and notification adapter for the native ZoneCode outbox. No production
// service, mobile device, sender account or installed extension participates in this test.
package control

import (
	"bufio"
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"net/url"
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

// zcReadNotice asserts one correctly scoped foreground event. Older hosts may announce a run a second time with
// run.ended; a mounted host has no such frame, and the controller's own tests refuse one.
func zcReadNotice(t *testing.T, viewer *websocket.Conn, f Frame) {
	t.Helper()
	_, notice := zcReceive(t, viewer, "run.completed")
	if notice.RunID != f.RunID || notice.Status != f.Status || notice.ComputerID != f.ComputerID ||
		notice.WorkspacePath != f.WorkspacePath || notice.ChatArea != f.ChatArea || notice.ConversationID != f.ConversationID ||
		notice.Prompt != "" || notice.Result != "" || notice.ItemID != f.ItemID || notice.QueueID != f.QueueID || notice.Target != f.Target || notice.TargetVersion != f.TargetVersion {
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
	pipe, native := zcStartNative(t, endpoint, "runtime::tests::fifo::reports::controller_receipts")
	scanner := bufio.NewScanner(pipe)
	var owner *websocket.Conn
	var epoch string
	var opens, closes, frames, pushes, notices, restarts, conflicts int
	var beforeRestart Workspace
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
			owner = zcHostSocket(t, endpoint.Host, scanner.Bytes())
			reply, _ = zcReceive(t, owner, "hello")
			epoch = zcMounted(t, reply, epoch)
			opens++
		case "workspace.attach":
			if owner == nil {
				t.Fatal("missing host socket")
			}
			reply = zcMount(t, owner, scanner.Bytes())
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
			if closes == 1 {
				if frames != 6 || lost.RunID == "" || !beforeRestart.Running || beforeRestart.RunID == lost.RunID || beforeRestart.Owner.BindingID == "" {
					t.Fatal("restart missed the active successor or committed predecessor")
				}
				// Drop the entire controller, including its cached owners, sessions and peers.
				// Reopen the committed repository, not a copy of the server's hot state.
				repo, config := app.store.repo, app.config
				viewer.Close()
				app.Close()
				server.Close()
				store, err := OpenStore(t.Context(), repo)
				if err != nil {
					t.Fatal(err)
				}
				store.View(func(st State) {
					w := st.Workspaces[Scope(lost.ComputerID, lost.WorkspacePath, lost.ChatArea, lost.ConversationID)]
					if w.Owner != beforeRestart.Owner || w.RunID != beforeRestart.RunID || len(st.RunLedger) != len(seen) || w.RemoteQueueV1 {
						t.Fatal("ownership, run or committed receipts did not survive cold start")
					}
				})
				server = httptest.NewUnstartedServer(nil)
				t.Cleanup(server.Close)
				config.Origin = "http://" + server.Listener.Addr().String()
				app, err = NewServer(store, config)
				if err != nil {
					t.Fatal(err)
				}
				t.Cleanup(app.Close)
				server.Config.Handler = app
				server.Start()
				endpoint, err = url.Parse(server.URL)
				if err != nil || endpoint.Hostname() != "127.0.0.1" {
					t.Fatal("expected local restart")
				}
				viewer = dial(t, server, "")
				restarts++
			}
			reply = []byte(`{"closed":true}`)
		case "workspace.status":
			if owner == nil || !f.RemoteQueueV1 || !f.Ready {
				t.Fatal("unconfirmed workspace")
			}
			zcSend(t, owner, json.RawMessage(scanner.Bytes()))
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
			if i == 6 {
				if opens != 2 {
					t.Fatal("replay before reconnect")
				}
				zcCheckReplay(t, lost, f)
			}
			if seen[f.RunID] != (i == 6) {
				t.Fatal("unexpected duplicate execution")
			}
			seen[f.RunID] = true
			if i == 2 || i == 3 {
				zcSetPush(t, app, i == 3)
			}
			zcSend(t, owner, json.RawMessage(scanner.Bytes()))
			var ack Frame
			reply, ack = zcReceive(t, owner, "queue.saved")
			if queueRouteOf(ack) != queueRouteOf(f) || ack.RunID != f.RunID || ack.QueueID != f.QueueID || ack.ItemID != f.ItemID || ack.Status != f.Status {
				t.Fatal("controller saved the wrong result")
			}
			if i != 6 {
				zcReadNotice(t, viewer, f)
				notices++
			}
			app.store.View(func(st State) {
				ws := st.Workspaces[Scope(f.ComputerID, f.WorkspacePath, f.ChatArea, f.ConversationID)]
				if (i == 0 || i == 1 || i == 5) && (!ws.Running || ws.RunID == "" || ws.RunID == f.RunID) {
					t.Fatal("report displaced the next run")
				}
				if i == 5 {
					beforeRestart = ws
				}
				if i == 6 && ws.Owner != beforeRestart.Owner {
					t.Fatal("restart changed the directory grant")
				}
				if i == 4 && ws.Running {
					t.Fatal("failed turn did not hold the successor")
				}
				if len(st.RunLedger) != len(seen) || len(st.Commands) != 0 {
					t.Fatal("delivery was lost, duplicated or dispatched")
				}
			})
			if i == 6 {
				// The very same result can be saved again; a changed event cannot.
				for _, change := range []func(*Frame){
					func(v *Frame) { v.Status = "unknown" },
					func(v *Frame) { v.ItemID = ID() },
					func(v *Frame) { v.QueueID = Digest(ID()) },
					func(v *Frame) { v.OccurredAt-- },
				} {
					bad := f
					change(&bad)
					var message map[string]any
					if err := json.Unmarshal(scanner.Bytes(), &message); err != nil {
						t.Fatal(err)
					}
					message["status"], message["queueId"], message["itemId"], message["occurredAt"] = bad.Status, bad.QueueID, bad.ItemID, bad.OccurredAt
					zcSend(t, owner, message)
					if _, rejected := zcReceive(t, owner, "error"); rejected.Code != "QUEUE_CONFLICT" {
						t.Fatal("wrong conflict", rejected.Code)
					}
					conflicts++
				}
			}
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
	main, parallel := native.inputs(t)
	zcEvidence(t, "passed", map[string]int{"frames": frames, "unique": len(seen), "notices": notices, "pushes": pushes, "inputs": main, "parallelInputs": parallel, "restarts": restarts, "conflicts": conflicts})
	if frames != 9 || len(seen) != 8 || opens != 2 || closes != 2 || pushes != 7 || notices != 8 || len(queues) != 2 || queues["main"] == queues["parallel"] {
		t.Fatalf("unexpected result counts: frames=%d notices=%d pushes=%d", frames, notices, pushes)
	}
	select {
	case <-alerts:
		t.Fatal("duplicate or disabled push")
	case <-time.After(150 * time.Millisecond):
	}
	t.Logf("queue.ended=%d saved=%d unique=%d foreground=%d push=%d disabled=1; ordered replay=2; direct commands=0", frames, frames, len(seen), notices, pushes)
}

// run.ended belongs to the old protocol, not the mounted socket. Check both
// orders over the original host connection. A final marker drains the viewer.
func TestZoneCodeLegacyReceipts(t *testing.T) {
	app, server, _ := fixture(t)
	host, viewer := dial(t, server, "a"), dial(t, server, "")
	f := Frame{Type: "workspace.status", ComputerID: "a", WorkspacePath: "file:///fixture", Target: "target", TargetVersion: 1, Ready: true, RemoteQueueV1: true, RequestID: ID(), Seq: 1}
	zcSend(t, host, f)
	_, registered := zcReceive(t, host, "queue.registered")
	f.Epoch, f.RequestID, f.Status, f.OccurredAt = registered.Epoch, "", "succeeded", NowMS()
	var completed, metadata, saved, conflicts, receipts int
	for _, legacyFirst := range []bool{true, false} {
		f.Type, f.RunID, f.ItemID, f.QueueID = "queue.ended", ID(), ID(), Digest(ID())
		legacy := f
		legacy.Type, legacy.ItemID, legacy.QueueID, legacy.Epoch = "run.ended", "", "", ""
		order := []Frame{f, legacy, f, legacy}
		if legacyFirst {
			order = []Frame{legacy, f, legacy, f}
		}
		for i, message := range order {
			zcSend(t, host, message)
			kind := "queue.saved"
			if message.Type == "run.ended" {
				kind = "run.saved"
			}
			_, ack := zcReceive(t, host, kind)
			if ack.RunID != f.RunID || ack.ItemID != message.ItemID || ack.QueueID != message.QueueID {
				t.Fatal("wrong legacy correlation")
			}
			saved++
			if i == 0 {
				_, notice := zcReceive(t, viewer, "run.completed")
				if notice.RunID != f.RunID || notice.ItemID != message.ItemID {
					t.Fatal("duplicate completion")
				}
				completed++
			} else if i == 1 && legacyFirst {
				_, notice := zcReceive(t, viewer, "queue.metadata")
				if notice.RunID != f.RunID || notice.ItemID != f.ItemID || notice.OccurredAt != f.OccurredAt {
					t.Fatal("missing queue enrichment")
				}
				metadata++
			}
		}
		legacy.Status = "failed"
		zcSend(t, host, legacy)
		if _, rejected := zcReceive(t, host, "error"); rejected.Code != "QUEUE_CONFLICT" {
			t.Fatal("conflicting legacy outcome")
		}
		conflicts++
	}
	app.notify("u", map[string]any{"type": "fixture.barrier"})
	zcReceive(t, viewer, "fixture.barrier")
	app.store.View(func(st State) {
		receipts = len(st.RunLedger)
		for _, r := range st.RunLedger {
			if r.Status != "succeeded" || r.Queue == "" || r.Item == "" {
				t.Fatal("lost queue identity")
			}
		}
	})
	zcEvidence(t, "passed", map[string]int{"completed": completed, "metadata": metadata, "receipts": receipts, "saved": saved, "conflicts": conflicts})
}

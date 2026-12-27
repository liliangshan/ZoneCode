// Exercise only the isolated controller; protocol probes are not product capabilities.
package control

import (
	"context"
	"encoding/json"
	"testing"

	"github.com/gorilla/websocket"
)

func zcHubStatus(t *testing.T, conn *websocket.Conn, route Frame, epoch string, seq int64, rejection string) {
	t.Helper()
	route.Type, route.Seq, route.Ready, route.RemoteQueueV1, route.RequestID = "workspace.status", seq, true, true, ID()
	zcSend(t, conn, route)
	ack := zcRead(t, conn)
	if ack.RequestID != route.RequestID || ack.ComputerID != route.ComputerID || ack.WorkspacePath != route.WorkspacePath || ack.ChatArea != route.ChatArea || ack.ConversationID != route.ConversationID {
		t.Fatal("uncorrelated status")
	}
	if rejection != "" {
		if ack.Type != "error" || ack.Code != rejection {
			t.Fatal("missing status rejection")
		}
		return
	}
	route.Epoch = epoch
	if epoch == "" || ack.Type != "queue.registered" || queueRouteOf(ack) != queueRouteOf(route) {
		t.Fatal("unexpected registration")
	}
}

func TestZoneCodeHubRoutes(t *testing.T) {
	zcEvidence(t, "passed", zcRunHub(t, "routes"))
}

// Missing negotiated capabilities are not a pass. If an upgraded controller
// advertises them, require an actual exercise instead of keeping a stale skip.
func zcLegacyOnly(t *testing.T, hello map[string]any, capability string) {
	t.Helper()
	if hello["type"] != "hello" || hello["remoteQueueV1"] != true {
		t.Fatal("not a queue-capable fixture")
	}
	if v, exists := hello[capability]; exists && v != false {
		t.Fatalf("%s now advertised; exercise the negotiated protocol", capability)
	}
}

// The client closes project A, opens it again on the same connection, and everything late of the first opening arrives.
func TestZoneCodeSameSocketRemount(t *testing.T) {
	zcEvidence(t, "passed", zcRunHub(t, "remount"))
}

// Both physical layouts have exactly the same legacy wire representation.
// The labels describe the user's intended relation, never authentication facts.
func zcLegacyPair(t *testing.T, relation string, counts map[string]int) {
	t.Helper()
	app, server, _ := fixture(t)
	const path = "file:///fixture/shared-root"
	var routes [2]Frame
	var hosts, viewers [2]*websocket.Conn
	for i, id := range []string{"a", "b"} {
		r := zcRouteFor(path, "main", "main", 1)
		r.ComputerID = id
		host, hello := dialWithHello(t, server, id)
		zcLegacyOnly(t, hello, "hostBindingV1")
		r.Epoch, _ = hello["epoch"].(string)
		hosts[i], routes[i] = host, r
		viewers[i] = dial(t, server, "")
	}
	if routes[0].Epoch == "" || routes[0].Epoch == routes[1].Epoch {
		t.Fatal("expected separate legacy peers")
	}
	zcBind(t, server, routes[0])
	second := routes[1]
	ensure := func(r Frame, confirmed bool, extra string, status int, code string) {
		t.Helper()
		body := map[string]any{"computerId": r.ComputerID, "workspacePath": r.WorkspacePath,
			"chatArea": r.ChatArea, "conversationId": r.ConversationID, "target": r.Target,
			"targetVersion": r.TargetVersion, "directoryBinding": true, "confirmed": confirmed}
		if extra != "" {
			body["deviceRelation"] = extra
		}
		got, value := chatRequest(t, server.URL, "POST", "/workspaces/ensure", body)
		if got != status || value["code"] != code {
			t.Fatalf("unexpected legacy ensure outcome: HTTP %d", got)
		}
	}
	// Cancel before consent: list only. Then check that even an unconfirmed
	// ensure cannot borrow a's grant. A grouping hint is not an API for pairing.
	if status, _ := chatRequest(t, server.URL, "GET", "/workspaces", nil); status != 200 {
		t.Fatal("catalog failed")
	}
	checkNoGrant := func() {
		t.Helper()
		app.store.View(func(st State) {
			if _, exists := st.Workspaces[Scope(second.ComputerID, path, "main", "main")]; exists || len(st.Commands) != 0 {
				t.Fatal("unexpected grant or dispatch")
			}
		})
	}
	checkNoGrant()
	counts["cancelChecks"]++
	ensure(second, false, "", 409, "BIND_CONFIRM_REQUIRED")
	counts["unconfirmedRejected"]++
	ensure(second, true, relation, 400, "INVALID_REQUEST")
	counts["relationRejected"]++
	checkNoGrant()
	// Explicitly recreate two already-confirmed legacy bindings, not an
	// automatic fallback after a failed pairing request.
	zcBind(t, server, second)
	for i, r := range routes {
		zcHubStatus(t, hosts[i], r, r.Epoch, 1, "")
		counts[relation+"Owners"]++
	}
	for i, r := range routes {
		r.Type, r.Queue, r.CSRF = "queue.request", json.RawMessage(`{"op":"read"}`), "csrf"
		wrong := r
		wrong.Epoch, wrong.RequestID = routes[1-i].Epoch, ID()
		zcSend(t, viewers[i], wrong)
		_, rejected := zcHubRaw(t, viewers[i], "error")
		if rejected.Code != "STALE_TARGET" || rejected.RequestID != wrong.RequestID {
			t.Fatal("missing cross-device rejection")
		}
		counts["staleRejected"]++
		zcSend(t, viewers[i], r)
		_, got := zcHubRaw(t, hosts[i], "queue.request")
		if queueRouteOf(got) != queueRouteOf(r) || got.RequestID != r.RequestID {
			t.Fatal("wrong legacy recipient")
		}
		counts[relation+"Reads"]++
		// No real queue behind these two protocol peers: refuse the read.
		got.Type, got.Code, got.Queue = "queue.reply", "QUEUE_UNAVAILABLE", nil
		zcSend(t, hosts[i], got)
		_, result := zcHubRaw(t, viewers[i], "queue.result")
		if result.Code != got.Code || result.RequestID != r.RequestID || queueRouteOf(result) != queueRouteOf(r) {
			t.Fatal("wrong legacy reply")
		}
		counts["readRejected"]++
	}
	for i, r := range routes {
		// Ordered barriers on both sockets catch extra deliveries without sleeps.
		zcHubStatus(t, hosts[i], r, r.Epoch, 2, "")
	}
	app.store.View(func(st State) {
		counts["newCommands"] += len(st.Commands)
		for _, r := range routes {
			row := st.Workspaces[Scope(r.ComputerID, path, "main", "main")]
			if st.Computers[r.ComputerID].UserID != "u" || !row.DirectoryBinding || row.Path != path || row.Epoch != r.Epoch || row.Seq != 2 {
				t.Fatal("missing same-account legacy binding")
			}
			counts["bindings"]++
		}
	})
	if relation != "same" {
		return
	}

	// A correction with two unresolved historical tasks must not silently
	// drop either one. Exercise the legacy API's refusal, not a fake merge.
	ids := [2]string{ID(), ID()}
	if err := app.store.Update(context.Background(), func(st *State) error {
		for i, r := range routes {
			k := Scope(r.ComputerID, path, "main", "main")
			ws := st.Workspaces[k]
			ws.Active = ids[i]
			st.Workspaces[k] = ws
			st.Commands[ids[i]] = Command{ID: ids[i], UserID: "u", ComputerID: r.ComputerID, Path: path,
				ChatArea: "main", ConversationID: "main", Target: r.Target, Version: 1, Epoch: r.Epoch, Status: "unknown"}
		}
		return nil
	}); err != nil {
		t.Fatal("could not seed unresolved commands")
	}
	ensure(second, true, "correct", 400, "INVALID_REQUEST")
	counts["correctionRejected"]++
	for _, r := range routes {
		r.TargetVersion++
		ensure(r, true, "", 409, "UNRESOLVED_TASK")
		counts["replaceRejected"]++
	}
	app.store.View(func(st State) {
		if len(st.Commands) != len(ids) {
			t.Fatal("changed historical command count")
		}
		for i, r := range routes {
			row := st.Workspaces[Scope(r.ComputerID, path, "main", "main")]
			cmd := st.Commands[ids[i]]
			if row.Active != ids[i] || row.TargetVersion != 1 || row.Revoked || cmd.ComputerID != r.ComputerID || cmd.Status != "unknown" || cmd.Resolved {
				t.Fatal("lost unresolved legacy task")
			}
			counts["unresolvedRetained"]++
		}
	})
}

func TestZoneCodeDeviceGrouping(t *testing.T) {
	counts := map[string]int{"hostBindingV1": 0}
	for _, relation := range []string{"same", "different"} {
		zcLegacyPair(t, relation, counts)
	}
	zcEvidence(t, "unsupported", counts)
}

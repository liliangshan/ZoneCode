// D10: the real desktop connection, including a partially lost mount reply.
package control

import (
	"encoding/json"
	"net"
	"strings"
	"sync"
	"testing"
)

func TestZoneCodeBatch(t *testing.T) {
	app, server, _ := fixture(t)
	wire := zcListen(t, server)
	zcHurry(t, app)
	var mu sync.Mutex
	var held zcWord
	var missing string
	var drop bool
	// The controller commits the whole part. Only one directory's reply is
	// withheld. A late copy of the original part is then delivered verbatim.
	wire.change = func(w zcWord) []byte {
		if w.Type == "hello" {
			return zcScaled(w.raw)
		}
		mu.Lock()
		defer mu.Unlock()
		if drop && w.Type == "workspace.synced" {
			var frame map[string]any
			if json.Unmarshal(w.raw, &frame) != nil {
				return w.raw
			}
			items := frame["items"].([]any)
			if len(items) != 3 {
				return w.raw
			}
			held = w
			drop = false
			missing = items[1].(map[string]any)["workspacePath"].(string)
			frame["items"] = []any{items[2], items[0]}
			raw, _ := json.Marshal(frame)
			return raw
		}
		return w.raw
	}
	d := zcStartDesktop(t, wire.server.Listener.Addr().(*net.TCPAddr).Port, "remote::hub::tests::controller::controller_connection")
	projects := d.do(t, "start", map[string]any{"root": t.TempDir(), "projects": 4, "fast": zcFast}).Projects
	d.until(t, "online")
	zcUntil(t, "account", func() bool { return d.do(t, "look", nil).Checked })
	for i := range 3 {
		if s := d.do(t, "authorize", map[string]any{"project": i}); s.Problem != "" {
			t.Fatal("grant refused", s.Problem)
		}
	}
	zcUntil(t, "first six routes", func() bool { return zcLook(t, app).routes == 6 })
	d.act(t, "disconnect")
	zcUntil(t, "disconnected", func() bool { return zcLook(t, app).host == nil })
	mu.Lock()
	drop = true
	mu.Unlock()
	d.act(t, "connect")
	d.until(t, "online")
	zcUntil(t, "combined attach", func() bool { mu.Lock(); defer mu.Unlock(); return missing != "" })
	mu.Lock()
	path, old := missing, held
	mu.Unlock()
	epoch := old.Epoch
	match := func(w zcWord) bool { return w.Epoch == epoch }
	var open zcOpen
	zcUntil(t, "item recovery", func() bool {
		open = zcLook(t, app)
		if open.host == nil || open.host.epoch != epoch || open.routes != 6 || len(open.mounts) != 3 {
			return false
		}
		seen := d.do(t, "look", nil)
		for i := range 3 {
			shown := seen.Presence[projects[i].ID]
			if shown.Main != "online" || shown.Parallel != "online" {
				return false
			}
		}
		return true
	})
	counts := map[string]int{"mounted": len(open.mounts), "areas": open.routes, "private": 0, "inputs": 0}
	if len(wire.find(true, "workspace.attach", match)) != 0 || !open.host.batchSync {
		t.Fatal("not a negotiated connection")
	}
	parts := wire.find(true, "workspace.sync", match)
	if len(parts) != 2 || parts[0].RequestID == parts[1].RequestID {
		t.Fatal("unexpected reopens", len(parts))
	}
	var second struct{ Items []hostFrame }
	if json.Unmarshal(parts[1].raw, &second) != nil || len(second.Items) != 1 || second.Items[0].WorkspacePath != path || second.Items[0].MountID != "2" {
		t.Fatal("retried more than the missing member")
	}
	counts["lost"], counts["recovered"] = 1, len(second.Items)
	for dir, m := range open.mounts {
		if dir != path && m.MountID == "1" {
			counts["kept"]++
		}
	}
	if len(wire.find(true, "workspace.status", func(w zcWord) bool { return match(w) && w.WorkspacePath == path && w.MountID == "1" })) != 0 {
		t.Fatal("unacknowledged mount became ready")
	}
	wire.repeat(t, old, nil)
	// Wait for a heartbeat from each of the original six chats, not a Ping or an idle timer.
	renewed := map[string]bool{}
	zcUntil(t, "six renewals", func() bool {
		for _, w := range wire.find(false, "workspace.renewed", match) {
			var ack struct{ Items []hostFrame }
			if json.Unmarshal(w.raw, &ack) != nil {
				t.Fatal("malformed renewal")
			}
			for _, item := range ack.Items {
				m := open.mounts[item.WorkspacePath]
				if item.Code != "" || m == nil || item.MountID != m.MountID {
					t.Fatal("wrong renewal", item.Code)
				}
				rows := wire.find(true, "workspace.status", func(s zcWord) bool {
					return match(s) && s.WorkspacePath == item.WorkspacePath && s.ChatArea == item.ChatArea && s.Seq == item.Seq && s.MountID == item.MountID
				})
				if len(rows) != 1 {
					t.Fatal("not renewing a confirmed full status")
				}
				renewed[Scope(item.ComputerID, item.WorkspacePath, item.ChatArea, item.ConversationID)] = true
			}
		}
		return len(renewed) == 6
	})
	counts["renewals"] = len(renewed)
	after := zcLook(t, app)
	if after.host != open.host || after.routes != 6 || after.mounts[path] != open.mounts[path] || len(wire.find(true, "workspace.status", match)) != 6 {
		t.Fatal("late ACK changed a registration or renewal required a full replay")
	}
	counts["late"]++
	for _, pair := range d.do(t, "tasks", nil).Tasks {
		for _, area := range pair {
			counts["inputs"] += area.Inputs
		}
	}
	d.quit(t)
	wire.mu.Lock()
	said := strings.Join(wire.said, "\n")
	wire.mu.Unlock()
	for _, id := range []string{projects[3].Path, projects[3].ID, projects[3].Parallel} {
		if strings.Contains(said, id) {
			counts["private"]++
		}
	}
	zcEvidence(t, "passed", counts)
}

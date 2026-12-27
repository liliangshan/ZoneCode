// D23. Only the desktop can decide. A real child requests permission for a harmless
// marker in its temporary directory. Without an allow response that file cannot appear.
package control

import (
	"encoding/json"
	"net"
	"net/http"
	"strings"
	"testing"
	"time"
)

// Real desktop + independent cookie and mini-program sockets. A second
// decision in the same window must not reach the controlled child's pipe.
func TestZoneCodeApproval(t *testing.T) {
	app, server, token, csrf := miniFixture(t)
	wire := zcListen(t, server)
	d := zcStartDesktop(t, wire.server.Listener.Addr().(*net.TCPAddr).Port, "remote::hub::tests::controller::controller_connection")
	projects := d.do(t, "start", map[string]any{"root": t.TempDir(), "projects": 1}).Projects
	d.until(t, "online")
	zcUntil(t, "catalog", func() bool { return d.do(t, "look", nil).Checked })
	step := map[string]any{"project": 0}
	d.do(t, "document", step)
	d.do(t, "observe", step)
	d.do(t, "authorize", step)
	var route zcWord
	zcUntil(t, "main registered", func() bool {
		words := wire.find(true, "workspace.status", func(w zcWord) bool {
			return w.WorkspacePath == projects[0].Path && w.ChatArea == "main" && w.RemoteQueueV1
		})
		if len(words) == 0 {
			return false
		}
		route = words[len(words)-1]
		return zcLook(t, app).routes == 2
	})
	mini := zcSocket(t, server.Listener.Addr().String(), http.Header{"Authorization": {"Bearer " + token}, "Referer": {testMiniReferer}})
	zcNext(t, mini, "hello")
	web := dial(t, server, "")
	viewers := []zcTaskPage{{&zcPhone{app, web, map[string]Frame{}, map[string]string{}}, "csrf", route}, {&zcPhone{app, mini, map[string]Frame{}, map[string]string{}}, csrf, route}}
	var queue string
	for _, p := range viewers {
		f := p.frame("queue.request", ID())
		f.Queue = json.RawMessage(`{"op":"read"}`)
		f.WatchApprovals = true
		zcSend(t, p.conn, f)
		queue = p.result(t, f.RequestID, "").Snapshot.QueueID
	}
	viewers[0].call(t, map[string]any{"op": "submit", "queueId": queue, "submissionId": ID(), "draftRevision": 1, "prompt": "document"}, "")
	zcUntil(t, "permission pending", func() bool {
		return len(wire.find(true, "workspace.status", func(w zcWord) bool { return w.WaitReason == desktopApproval })) > 0
	})
	d.do(t, "bind-document", step)
	var decisions []map[string]any
	for i, p := range viewers {
		var card map[string]any
		if json.Unmarshal(zcNext(t, p.conn, "approval.request"), &card) != nil || card["document"] != "NOTES.md" || card["tool"] != "Write" || card["viewRevision"] != p.revisions[zcChat(route)] || card["updatedInput"] != nil || card["input"] != nil || card["toolUseId"] == "marker" {
			t.Fatal("invalid projection")
		}
		for _, k := range []string{"document", "tool", "bytes"} {
			delete(card, k)
		}
		card["type"], card["requestId"], card["csrf"], card["decision"] = "approval.decide", ID(), p.csrf, []string{"allow", "deny"}[i]
		decisions = append(decisions, card)
	}
	if decisions[0]["approvalId"] != decisions[1]["approvalId"] || decisions[0]["viewRevision"] == decisions[1]["viewRevision"] {
		t.Fatal("not two views of the same request")
	}
	zcSend(t, web, decisions[0])
	zcUntil(t, "first forwarded", func() bool { return len(wire.find(false, "approval.decide", nil)) == 1 })
	zcSend(t, mini, decisions[1])
	ack := viewers[0].answer(t, decisions[0]["requestId"].(string))
	if ack.Type != "approval.ack" || ack.Code != "" || ack.Decision != "allow" {
		t.Fatal("native decision unconfirmed", ack.Type, ack.Code)
	}
	refused := viewers[1].answer(t, decisions[1]["requestId"].(string))
	if refused.Type != "error" || refused.Code != "STALE_TARGET" && refused.Code != "APPROVAL_RESERVED" {
		t.Fatal("second decision was not refused")
	}
	var done zcSeen
	zcUntil(t, "one verified file write", func() bool { done = d.do(t, "inspect", step); return done.Performed && done.Responses == 1 })
	d.quit(t)
	zcEvidence(t, "passed", map[string]int{"viewers": len(viewers), "decisions": len(wire.find(false, "approval.decide", nil)), "written": done.Responses, "performed": 1, "refused": 1, "questions": len(wire.find(false, "question.answer", nil))})
}

func TestZoneCodeDesktopWait(t *testing.T) {
	app, server, token, csrf := miniFixture(t)
	wire := zcListen(t, server)
	wire.legacyWait = true // Preserve D23's previous-controller downgrade.
	d := zcStartDesktop(t, wire.server.Listener.Addr().(*net.TCPAddr).Port, "remote::hub::tests::controller::controller_connection")
	projects := d.do(t, "start", map[string]any{"root": t.TempDir(), "projects": 2}).Projects
	d.until(t, "online")
	zcUntil(t, "account ready", func() bool { return d.do(t, "look", nil).Checked })
	for n := range projects {
		d.do(t, "observe", map[string]any{"project": n})
		if s := d.do(t, "authorize", map[string]any{"project": n}); s.Problem != "" {
			t.Fatal("grant failed", s.Problem)
		}
	}
	d.do(t, "permission", map[string]any{"project": 0})
	zcUntil(t, "four routes", func() bool { return zcLook(t, app).routes == 4 })
	mini := zcSocket(t, server.Listener.Addr().String(), http.Header{"Authorization": {"Bearer " + token}, "Referer": {testMiniReferer}})
	zcNext(t, mini, "hello")
	web := dial(t, server, "")
	watch := dial(t, server, "")
	counts := map[string]int{"performed": 0}
	type turn struct {
		page      zcTaskPage
		step      map[string]any
		item, run string
		snap      zcTaskSnapshot
	}
	turns := [2]turn{}
	for n, reason := range []string{"desktopApproval", "desktopQuestion"} {
		area := []string{"main", "parallel"}[n]
		match := func(w zcWord) bool {
			return w.WorkspacePath == projects[n].Path && w.ChatArea == area && w.RemoteQueueV1
		}
		var route zcWord
		zcUntil(t, "registered route", func() bool {
			rows := wire.find(true, "workspace.status", match)
			if len(rows) == 0 {
				return false
			}
			route = rows[len(rows)-1]
			return len(wire.find(false, "queue.registered", func(w zcWord) bool { return w.RequestID == route.RequestID })) == 1
		})
		p := zcTaskPage{&zcPhone{app, mini, map[string]Frame{}, map[string]string{}}, csrf, route}
		if n == 1 {
			p.conn, p.csrf = web, "csrf"
		}
		// Select the existing area, including its exact target and owner epoch.
		selectChat := func() {
			selectFrame := p.frame("chat.selectExisting", ID())
			zcSend(t, p.conn, selectFrame)
			if selected := p.answer(t, selectFrame.RequestID); selected.Type != "chat.selected" || selected.Code != "" || queueRouteOf(selected) != queueRouteOf(route.Frame) {
				t.Fatal("did not confirm the original area", n)
			}
			counts["selected"]++
		}
		selectChat()
		initial := p.read(t)
		id := ID()
		submit := map[string]any{"op": "submit", "queueId": initial.QueueID, "submissionId": id, "draftRevision": 1, "prompt": "synthetic-work"}
		item := p.call(t, submit, "").item(t, id)
		// Verify the actual viewer event, not just what the native socket sent.
		var event Frame
		_ = watch.SetReadDeadline(time.Now().Add(10 * time.Second))
		for {
			if err := watch.ReadJSON(&event); err != nil {
				t.Fatal("missing wait event", n, err)
			}
			if event.Type == "workspace.changed" && event.WorkspacePath == route.WorkspacePath && event.ChatArea == area && event.WaitReason == reason {
				break
			}
			event = Frame{}
		}
		if event.RunID == "" || !event.IsRunning || event.Generating == nil || !*event.Generating || event.WaitingApproval != (n == 0) || len(event.Questions) != 0 || event.Target != route.Target || event.TargetVersion != route.TargetVersion {
			t.Fatal("wrong wait event", n)
		}
		words := wire.find(true, "workspace.status", func(w zcWord) bool { return match(w) && w.WaitReason == reason && w.RunID == event.RunID })
		if len(words) == 0 {
			t.Fatal("missing original wait", n)
		}
		for _, w := range words {
			var fields map[string]json.RawMessage
			if json.Unmarshal(w.raw, &fields) != nil || fields["questions"] != nil || fields["toolNames"] != nil || strings.Contains(string(w.raw), "approved-marker") {
				t.Fatal("private control escaped", n)
			}
		}
		if n == 1 {
			// Reconnect the parallel viewer without carrying over any view proof.
			// Lookup is the client's recovery path. Separately replay a duplicate
			// submission to verify that the desktop does not perform it twice.
			_ = p.conn.Close()
			p.zcPhone = &zcPhone{app, dial(t, server, ""), map[string]Frame{}, map[string]string{}}
			selectChat()
			if s := p.read(t); s.QueueID != initial.QueueID || s.RunID != event.RunID {
				t.Fatal("viewer reconnected to another queue or run")
			}
			lookup := map[string]any{"op": "lookup", "queueId": initial.QueueID, "submissionId": id}
			if p.call(t, lookup, "").item(t, id) != item {
				t.Fatal("original submission not recovered")
			}
			counts["recovered"]++
			if p.call(t, submit, "").item(t, id) != item {
				t.Fatal("duplicate submission created another task")
			}
			counts["duplicate"]++
		}
		state := p.read(t)
		if !state.CanStop || state.RunID != event.RunID || len(state.Items) != 1 || state.Items[0].ItemID != item {
			t.Fatal("waiting execution lost stop grant", n)
		}
		step := map[string]any{"project": n, "parallel": n == 1, "runId": event.RunID}
		seen := d.do(t, "inspect", step)
		if seen.RunID != event.RunID || seen.Waiting != []string{"permission", "question"}[n] || seen.Responses != 0 || seen.Performed || len(seen.Received) != 1 {
			t.Fatal("wait is not pending on the desktop", n, seen.Waiting, seen.Responses)
		}
		counts[[]string{"approvals", "questions"}[n]]++
		// An old or forged viewer cannot turn a wait into an answer.
		answer := p.frame("question.answer", ID())
		answer.QuestionID = ID()
		answer.Selections = []QuestionChoice{{Selected: []int{0}}}
		zcSend(t, p.conn, answer)
		if f := p.answer(t, answer.RequestID); f.Type != "error" || f.Code != "QUESTION_EXPIRED" {
			t.Fatal("unexpected remote answer", f.Type, f.Code)
		}
		counts["refused"]++
		turns[n] = turn{p, step, item, event.RunID, state}
	}
	approval, question := turns[0], turns[1]
	stop := map[string]any{"op": "stop", "queueId": approval.snap.QueueID, "queueVersion": approval.snap.Version, "runId": approval.run}
	approval.page.call(t, stop, "")
	saved := func(turn turn, status string) {
		t.Helper()
		zcUntil(t, "terminal and matching acknowledgement", func() bool {
			return len(wire.find(false, "queue.saved", func(w zcWord) bool {
				return w.RunID == turn.run && w.ItemID == turn.item && w.QueueID == turn.snap.QueueID && w.Status == status
			})) == 1
		})
		zcUntil(t, "cleared wait on original route", func() bool {
			words := wire.find(true, "workspace.status", func(w zcWord) bool {
				return w.WorkspacePath == turn.page.chat.WorkspacePath && w.ChatArea == turn.page.chat.ChatArea
			})
			w := words[len(words)-1]
			return !w.IsRunning && w.RunID == "" && w.WaitReason == "" && !w.WaitingApproval && len(w.Questions) == 0
		})
	}
	saved(approval, "cancelled")
	if after := d.do(t, "inspect", approval.step); after.Results != 1 || after.Performed || after.Waiting != "" || after.Responses != 0 || len(after.Received) != 1 {
		t.Fatal("permission executed or remained pending", after.Waiting, after.Responses)
	}
	counts["stopped"]++
	if s := question.page.read(t); !s.CanStop || s.RunID != question.run {
		t.Fatal("stop crossed projects")
	}
	d.do(t, "reply", question.step)
	saved(question, "succeeded")
	if after := d.do(t, "inspect", question.step); after.Results != 1 || after.Waiting != "" || after.Responses != 1 || len(after.Received) != 1 || after.Received[0].ID != question.run {
		t.Fatal("desktop response did not finish the original execution")
	}
	counts["answered"]++
	for n, turn := range turns {
		s := turn.page.read(t)
		if s.RunID != "" || s.CanStop {
			t.Fatal("terminal still actionable", n)
		}
		rows := turn.page.call(t, map[string]any{"op": "results", "queueId": s.QueueID}, "").Results.Items
		if len(rows) != 1 || rows[0].ItemID != turn.item || rows[0].Readable != (n == 1) {
			t.Fatal("wrong result visibility", n)
		}
		if n == 1 {
			got := turn.page.call(t, map[string]any{"op": "resultDetail", "queueId": s.QueueID, "itemId": turn.item}, "")
			if got.ResultDetail.Text != "## Ready\n\nVerified reply 🧪" {
				t.Fatal("final answer missing")
			}
		}
		if d.do(t, "inspect", turn.step).Performed {
			counts["performed"]++
		}
	}
	for _, areas := range d.do(t, "tasks", nil).Tasks {
		for _, task := range areas {
			counts["inputs"] += task.Inputs
		}
	}
	counts["remoteAnswers"] = len(wire.find(false, "question.answer", nil))
	d.quit(t)
	wire.mu.Lock()
	counts["connections"] = wire.opened
	wire.mu.Unlock()
	app.store.View(func(st State) { counts["direct"], counts["saved"] = len(st.Commands), len(st.RunLedger) })
	zcEvidence(t, "passed", counts)
}

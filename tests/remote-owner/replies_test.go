// Isolated end-to-end result reads. The controller sees terminal metadata before
// any viewer asks for text. It has no access to the desktop's history files.
package control

import (
	"encoding/json"
	"net"
	"net/http"
	"strings"
	"testing"
)

func TestZoneCodeReplies(t *testing.T) {
	app, server, token, csrf := miniFixture(t)
	wire := zcListen(t, server)
	d := zcStartDesktop(t, wire.server.Listener.Addr().(*net.TCPAddr).Port, "remote::hub::tests::controller::controller_connection")
	d.do(t, "start", map[string]any{"root": t.TempDir(), "projects": 1})
	d.until(t, "online")
	zcUntil(t, "account ready", func() bool { return d.do(t, "look", nil).Checked })
	d.do(t, "observe", map[string]any{"project": 0})
	if s := d.do(t, "authorize", map[string]any{"project": 0}); s.Problem != "" {
		t.Fatal("grant refused", s.Problem)
	}
	zcUntil(t, "both routes", func() bool { return zcLook(t, app).routes == 2 })
	status := func(area string, waiting bool) zcWord {
		t.Helper()
		var last zcWord
		zcUntil(t, "registered chat", func() bool {
			words := wire.find(true, "workspace.status", func(w zcWord) bool { return w.ChatArea == area && w.RemoteQueueV1 })
			if len(words) == 0 {
				return false
			}
			last = words[len(words)-1]
			if waiting && (last.RunID == "" || last.WaitReason != "" || len(last.Questions) != 1 || last.WaitingApproval) {
				return false
			}
			return len(wire.find(false, "queue.registered", func(w zcWord) bool { return w.RequestID == last.RequestID && w.Code == "" })) > 0
		})
		return last
	}
	main, parallel := status("main", false), status("parallel", false)
	web := zcTaskPage{&zcPhone{app, dial(t, server, ""), map[string]Frame{}, map[string]string{}}, "csrf", parallel}
	phone := func() zcTaskPage {
		conn := zcSocket(t, server.Listener.Addr().String(), http.Header{"Authorization": {"Bearer " + token}, "Referer": {testMiniReferer}})
		zcNext(t, conn, "hello")
		return zcTaskPage{&zcPhone{app, conn, map[string]Frame{}, map[string]string{}}, csrf, parallel}
	}
	mini := phone()
	initial := mini.read(t)
	if initial.ResultCount == nil || *initial.ResultCount != 0 || !queueIDPattern.MatchString(initial.ResultSet) || initial.RecentResultsAvailable {
		t.Fatal("wrong empty result capabilities")
	}
	if web.read(t).ResultSet != initial.ResultSet {
		t.Fatal("different initial results")
	}
	id := ID()
	item := mini.call(t, map[string]any{"op": "submit", "queueId": initial.QueueID, "prompt": "private-input-canary", "draftRevision": 1, "submissionId": id, "images": []queueImageInput{}}, "").item(t, id)
	run := status("parallel", true).RunID
	d.do(t, "reply", map[string]any{"project": 0, "parallel": true, "runId": run})
	zcUntil(t, "confirmed terminal", func() bool {
		return len(wire.find(false, "queue.saved", func(w zcWord) bool { return w.RunID == run && w.ItemID == item && w.Status == "succeeded" })) == 1 && d.do(t, "tasks", nil).Tasks[0][1].Unsaved == 0
	})
	const answer = "## Ready\n\nVerified reply 🧪"
	for _, word := range wire.find(true, "queue.ended", nil) {
		if word.Result != "" || word.FinalReply != nil || word.Prompt != "" || word.Queue != nil || strings.Contains(string(word.raw), "Verified reply") {
			t.Fatal("terminal event contains body")
		}
	}
	counts := map[string]int{}
	list := map[string]any{"op": "results", "queueId": initial.QueueID}
	detail := map[string]any{"op": "resultDetail", "queueId": initial.QueueID, "itemId": item}
	// Web has not read the changed result set yet. The reconnecting miniapp has never read it.
	web.call(t, list, "QUEUE_CONFLICT")
	counts["stale"]++
	_ = mini.conn.Close()
	mini = phone()
	mini.call(t, detail, "QUEUE_CONFLICT")
	counts["refused"]++
	for _, p := range []zcTaskPage{web, mini} {
		snap := p.read(t)
		if snap.ResultCount == nil || *snap.ResultCount != 1 || snap.ResultSet == initial.ResultSet || snap.QueueID != initial.QueueID || snap.RecentResultsAvailable {
			t.Fatal("wrong result revision")
		}
		got := p.call(t, list, "")
		if got.ResultSet != snap.ResultSet || len(got.Results.Items) != 1 || got.Results.More {
			t.Fatal("bad list")
		}
		row := got.Results.Items[0]
		if row.ItemID != item || row.Status != "succeeded" || row.Number != 1 || row.Title != item[:8] || !row.Readable {
			t.Fatal("unreadable or wrong original task", row.Status, row.Readable)
		}
		body := p.call(t, detail, "")
		if body.ResultSet != snap.ResultSet || body.ResultDetail.ItemID != item || body.ResultDetail.Text != answer || body.ResultDetail.Truncated {
			t.Fatal("not the verified final answer")
		}
		counts["details"]++
	}
	web.chat = main
	other := web.read(t)
	if other.ResultCount == nil || *other.ResultCount != 0 {
		t.Fatal("sibling result leak")
	}
	web.call(t, detail, "QUEUE_CONFLICT")
	web.call(t, map[string]any{"op": "resultDetail", "queueId": other.QueueID, "itemId": item}, "NOT_FOUND")
	mini.call(t, map[string]any{"op": "resultDetail", "queueId": initial.QueueID, "itemId": item, "path": "other"}, "INVALID_REQUEST")
	counts["refused"] += 3
	for _, w := range wire.find(true, "queue.reply", nil) {
		var body map[string]json.RawMessage
		if len(w.Queue) == 0 || json.Unmarshal(w.Queue, &body) != nil {
			continue
		}
		if body["resultDetail"] != nil || body["results"] != nil {
			if len(body) != 2 || strings.Contains(string(w.Queue), "private-input-canary") || strings.Contains(string(w.Queue), "internal-progress") || strings.Contains(string(w.Queue), "sharedScope") {
				t.Fatal("private content in result projection")
			}
			if data := body["resultDetail"]; data != nil {
				var fields map[string]json.RawMessage
				if json.Unmarshal(data, &fields) != nil || len(fields) != 3 || fields["itemId"] == nil || fields["text"] == nil || fields["truncated"] == nil {
					t.Fatal("extra detail fields")
				}
			}
		}
	}
	for area, name := range []string{"main", "parallel"} {
		seen := d.do(t, "inspect", map[string]any{"project": 0, "parallel": area == 1})
		counts[name] = len(seen.Received)
		if seen.Results != area || len(seen.Received) != area || area == 1 && seen.Received[0].ID != run {
			t.Fatal("result read executed work")
		}
	}
	d.quit(t)
	app.store.View(func(st State) { counts["saved"], counts["direct"] = len(st.RunLedger), len(st.Commands) })
	zcEvidence(t, "passed", counts)
}

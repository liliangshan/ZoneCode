// D03 and D15: two authenticated viewers and a private desktop turn. Only the
// native queues can execute. Compare the controlled children's inputs, not UI rows.
package control

import (
	"encoding/json"
	"net"
	"net/http"
	"slices"
	"strings"
	"sync/atomic"
	"testing"
)

// zcTaskPage holds exactly one viewer and the last route that viewer read.
type zcTaskPage struct {
	*zcPhone
	csrf string
	chat zcWord
}

type zcTaskSnapshot struct {
	ResultSet              string
	ResultCount            *int
	RecentResultsAvailable bool
	QueueID, RunID         string
	Version                int64
	CanStop                bool
	Items                  []struct {
		ItemID, Text string
		Revision     int64
		CanStopItem  bool
		Images       []json.RawMessage
	}
}

type zcTaskReply struct {
	ResultSet string
	Results   struct {
		Items []struct {
			ItemID, Status, Title string
			Number                int
			Readable              bool
		}
		More bool
	}
	ResultDetail struct {
		ItemID, Text string
		Truncated    bool
	}
	Snapshot zcTaskSnapshot
	Receipt  *struct {
		ItemID, SubmissionID string
		DraftRevision        int64
	}
}

func (p zcTaskPage) frame(kind, id string) Frame {
	w := p.chat
	return Frame{Type: kind, RequestID: id, CSRF: p.csrf, ComputerID: w.ComputerID, WorkspacePath: w.WorkspacePath,
		ChatArea: w.ChatArea, ConversationID: w.ConversationID, Target: w.Target, TargetVersion: w.TargetVersion,
		Epoch: w.Epoch, ViewRevision: p.revisions[zcChat(w)]}
}

func (p zcTaskPage) send(t *testing.T, id string, op map[string]any) {
	t.Helper()
	f := p.frame("queue.request", id)
	body, err := json.Marshal(op)
	if err != nil {
		t.Fatal(err)
	}
	f.Queue = body
	zcSend(t, p.conn, f)
}

func (p zcTaskPage) result(t *testing.T, id, want string) zcTaskReply {
	t.Helper()
	f := p.answer(t, id)
	if f.Code != want || f.Type != "queue.result" && (f.Type != "error" || want == "") {
		t.Fatal("unexpected queue reply", f.Type, f.Code, "expected", want)
	}
	var reply zcTaskReply
	if want != "" {
		if len(f.Queue) != 0 {
			t.Fatal("a refusal disclosed queue data")
		}
		return reply
	}
	if queueRouteOf(f) != queueRouteOf(p.chat.Frame) || f.ViewRevision == "" || json.Unmarshal(f.Queue, &reply) != nil {
		t.Fatal("wrong route, missing view revision or malformed reply")
	}
	return reply
}

func (p zcTaskPage) call(t *testing.T, op map[string]any, want string) zcTaskReply {
	t.Helper()
	id := ID()
	p.send(t, id, op)
	return p.result(t, id, want)
}

func (p zcTaskPage) read(t *testing.T) zcTaskSnapshot {
	t.Helper()
	s := p.call(t, map[string]any{"op": "read"}, "").Snapshot
	if !queueIDPattern.MatchString(s.QueueID) {
		t.Fatal("missing public queue ID")
	}
	return s
}

func (r zcTaskReply) item(t *testing.T, id string) string {
	t.Helper()
	if r.Receipt == nil || r.Receipt.SubmissionID != id || r.Receipt.DraftRevision != 1 || r.Receipt.ItemID == "" {
		t.Fatal("no receipt for this submission")
	}
	return r.Receipt.ItemID
}

func TestZoneCodeTaskFlow(t *testing.T) {
	app, server, token, csrf := miniFixture(t)
	app.config.ImageDir = t.TempDir()
	wire := zcListen(t, server)
	// Withhold the first result acknowledgement, not the durable controller commit.
	var lost atomic.Bool
	wire.change = func(w zcWord) []byte {
		if w.Type == "queue.saved" && lost.CompareAndSwap(false, true) {
			return nil
		}
		return w.raw
	}
	d := zcStartDesktop(t, wire.server.Listener.Addr().(*net.TCPAddr).Port, "remote::hub::tests::controller::controller_connection")
	projects := d.do(t, "start", map[string]any{"root": t.TempDir(), "projects": 3}).Projects
	d.until(t, "online")
	zcUntil(t, "account ready", func() bool { return d.do(t, "look", nil).Checked })
	step := func(kind string, project int, parallel bool) zcSeen {
		t.Helper()
		return d.do(t, kind, map[string]any{"project": project, "parallel": parallel})
	}
	for n := range projects {
		step("observe", n, false)
	}
	private := step("private", 2, true).RunID
	if private == "" {
		t.Fatal("no private desktop turn")
	}
	// History is committed on settlement. Compare the live private turn against
	// its own baseline, not the finished turns' display projection.
	var before zcSeen
	zcUntil(t, "the private child received its input", func() bool {
		before = step("inspect", 2, true)
		return len(before.Received) == 1 && before.Received[0].ID == private
	})
	for n := range 2 {
		if s := step("authorize", n, false); s.Problem != "" {
			t.Fatal("grant refused", s.Problem)
		}
	}
	zcUntil(t, "both mounts", func() bool { return zcLook(t, app).routes == 4 })
	chat := func(project int, area string, waiting bool) zcWord {
		t.Helper()
		var last zcWord
		zcUntil(t, "current registered chat", func() bool {
			words := wire.find(true, "workspace.status", func(w zcWord) bool {
				return w.WorkspacePath == projects[project].Path && w.ChatArea == area && w.RemoteQueueV1
			})
			if len(words) == 0 {
				return false
			}
			last = words[len(words)-1]
			if waiting && (!last.IsRunning || last.RunID == "" || last.WaitReason != "" || len(last.Questions) != 1 || last.WaitingApproval) {
				return false
			}
			return len(wire.find(false, "queue.registered", func(w zcWord) bool { return w.RequestID == last.RequestID && w.Code == "" })) > 0
		})
		return last
	}
	phone := func(w zcWord, mini bool) zcTaskPage {
		t.Helper()
		p := &zcPhone{app: app, answers: map[string]Frame{}, revisions: map[string]string{}}
		if mini {
			p.conn = zcSocket(t, server.Listener.Addr().String(), http.Header{"Authorization": {"Bearer " + token}, "Referer": {testMiniReferer}})
			zcNext(t, p.conn, "hello")
			return zcTaskPage{p, csrf, w}
		}
		p.conn = dial(t, server, "")
		return zcTaskPage{p, "csrf", w}
	}
	a, b := phone(chat(0, "main", false), false), phone(chat(1, "main", false), true)
	qa, qb := a.read(t), b.read(t)
	if qa.QueueID == qb.QueueID || qa.CanStop || qb.CanStop {
		t.Fatal("initial queues not independent")
	}
	// The old direct entry must refuse even a valid command for this exact mount.
	direct := a.frame("task.submit", ID())
	direct.CommandID, direct.Prompt = ID(), "not-queued"
	zcSend(t, a.conn, direct)
	if f := a.answer(t, direct.RequestID); f.Code != "TARGET_UNAVAILABLE" {
		t.Fatal("direct dispatch", f.Type, f.Code)
	}
	counts := map[string]int{"oldRefused": 1}
	var refs []string
	addresses, pictures := zcPictures(t)
	if json.Unmarshal(addresses, &refs) != nil || len(refs) != 3 {
		t.Fatal("no synthetic inputs")
	}
	submit := func(q zcTaskSnapshot, id, text string) map[string]any {
		return map[string]any{"op": "submit", "queueId": q.QueueID, "submissionId": id, "draftRevision": 1, "prompt": text, "images": []queueImageInput{}}
	}
	lookup := func(q zcTaskSnapshot, id string) map[string]any {
		return map[string]any{"op": "lookup", "queueId": q.QueueID, "submissionId": id}
	}
	image := []map[string]string{{"ref": refs[0]}}
	request := ID()
	staging := a.frame("queue.request", request)
	staging.Queue, _ = json.Marshal(map[string]any{"images": image})
	if zcUpload(t, server.Client(), server.URL, staging, pictures, "") != 1 {
		t.Fatal("missing A attachment")
	}
	foreign := submit(qb, ID(), "wrong-folder")
	foreign["images"] = image
	b.call(t, foreign, "INPUT_IMAGE_UNAVAILABLE")
	if r := b.call(t, lookup(qb, foreign["submissionId"].(string)), ""); r.Receipt != nil {
		t.Fatal("a partial task was saved")
	}
	// Same request number on different sockets. Neither must consume the other's answer.
	idA, idB := ID(), ID()
	first, second := submit(qa, idA, "main-A"), submit(qb, idB, "main-B")
	first["images"] = image
	a.send(t, request, first)
	b.send(t, request, second)
	itemA := a.result(t, request, "").item(t, idA)
	// Let the second reply reach the network, but lose it before the phone reads it.
	zcUntil(t, "both native receipts", func() bool {
		return len(wire.find(true, "queue.reply", func(w zcWord) bool { return w.RequestID == request && w.Code == "" })) == 2
	})
	replies := wire.find(true, "queue.reply", func(w zcWord) bool { return w.RequestID == request })
	if len(replies) != 2 || replies[0].BrowserID == replies[1].BrowserID || replies[0].RelayID == replies[1].RelayID {
		t.Fatal("two viewers shared one request owner")
	}
	_ = b.conn.Close()
	liveA, liveB := chat(0, "main", true), chat(1, "main", true)
	if liveA.RunID == liveB.RunID || liveA.WorkspacePath == liveB.WorkspacePath {
		t.Fatal("shared execution or wrong waiting project")
	}
	b = phone(liveB, true)
	if b.read(t).QueueID != qb.QueueID {
		t.Fatal("changed queue on reconnect")
	}
	itemB := b.call(t, lookup(qb, idB), "").item(t, idB)
	if itemA == itemB || b.call(t, second, "").item(t, idB) != itemB {
		t.Fatal("duplicate submission made another item")
	}
	b.call(t, submit(qb, idB, "changed"), "SUBMISSION_CONFLICT")
	if a.call(t, lookup(qa, idB), "").Receipt != nil {
		t.Fatal("receipt leaked to another project")
	}
	aNow, bNow := a.read(t), b.read(t)
	for i, pair := range []struct {
		s          zcTaskSnapshot
		status     zcWord
		item, text string
		images     int
	}{
		{aNow, liveA, itemA, "main-A", 1}, {bNow, liveB, itemB, "main-B", 0},
	} {
		s := pair.s
		if !s.CanStop || s.RunID != pair.status.RunID || len(s.Items) != 1 || s.Items[0].ItemID != pair.item || s.Items[0].Text != pair.text || len(s.Items[0].Images) != pair.images || s.Items[0].CanStopItem {
			t.Fatal("queue and live owner disagree", i)
		}
	}
	stop := func(s zcTaskSnapshot, run string, version int64) map[string]any {
		return map[string]any{"op": "stop", "queueId": s.QueueID, "queueVersion": version, "runId": run}
	}
	b.call(t, stop(bNow, liveA.RunID, bNow.Version), "STALE_TARGET")
	b.call(t, stop(bNow, liveB.RunID, qb.Version), "QUEUE_CONFLICT")
	b.call(t, map[string]any{"op": "stopItem", "queueId": qb.QueueID, "queueVersion": bNow.Version, "itemId": itemB, "itemRevision": bNow.Items[0].Revision}, "STALE_TARGET")
	// An old viewer using the correct run is declined by the native host, not silently adapted.
	old := b.frame("task.stop", ID())
	old.RunID = liveB.RunID
	zcSend(t, b.conn, old)
	if f := b.answer(t, old.RequestID); f.Code != "TARGET_UNAVAILABLE" {
		t.Fatal("old stop accepted", f.Type, f.Code)
	}
	counts["oldRefused"]++
	if s := b.read(t); !s.CanStop || s.RunID != liveB.RunID {
		t.Fatal("a refused stop changed B")
	}
	// A read-only foreground viewer must see each result just once, even when
	// the acknowledgement to the desktop is lost. It never asks to run anything.
	observer := dial(t, server, "")
	b.call(t, stop(bNow, liveB.RunID, bNow.Version), "")
	zcUntil(t, "a lost acknowledgement", lost.Load)
	if s := a.read(t); !s.CanStop || s.RunID != liveA.RunID {
		t.Fatal("stopping B affected A")
	}
	// The controller already has B. The desktop must retry only its terminal report.
	matchB := func(w zcWord) bool { return w.RunID == liveB.RunID }
	zcUntil(t, "same result retransmitted", func() bool {
		return len(wire.find(true, "queue.ended", matchB)) >= 2 && d.do(t, "tasks", nil).Tasks[1][0].Unsaved == 0
	})
	step("finish", 0, false)
	d.do(t, "answer", map[string]any{"project": 0, "runId": liveA.RunID})
	zcUntil(t, "both results saved", func() bool {
		return len(wire.find(false, "queue.saved", nil)) >= 2 && d.do(t, "tasks", nil).Tasks[0][0].Unsaved == 0
	})
	_ = b.conn.Close()
	b = phone(liveB, true)
	if b.read(t).RunID != "" || b.call(t, lookup(qb, idB), "").item(t, idB) != itemB {
		t.Fatal("lost settled receipt")
	}
	b.call(t, stop(bNow, liveB.RunID, bNow.Version), "STALE_TARGET")
	terminal := map[string]Frame{}
	for _, w := range wire.find(true, "queue.ended", nil) {
		if f, ok := terminal[w.RunID]; ok {
			if f.ItemID != w.ItemID || f.Status != w.Status || f.OccurredAt != w.OccurredAt || queueRouteOf(f) != queueRouteOf(w.Frame) {
				t.Fatal("replay changed the result")
			}
			counts["replays"]++
		}
		terminal[w.RunID] = w.Frame
	}
	for _, want := range []struct {
		live                zcWord
		item, queue, status string
	}{
		{liveA, itemA, qa.QueueID, "succeeded"}, {liveB, itemB, qb.QueueID, "cancelled"},
	} {
		got := terminal[want.live.RunID]
		if got.ItemID != want.item || got.QueueID != want.queue || got.Status != want.status || queueRouteOf(got) != queueRouteOf(want.live.Frame) {
			t.Fatal("wrong terminal event")
		}
	}
	counts["unique"] = len(terminal)
	for _, run := range []string{liveB.RunID, liveA.RunID} {
		zcReadNotice(t, observer, terminal[run])
		counts["notices"]++
	}
	// A read is a barrier after both reports: no duplicate may be waiting behind A.
	read := a.frame("queue.request", ID())
	read.ViewRevision, read.Queue = "", json.RawMessage(`{"op":"read"}`)
	zcSend(t, observer, read)
	if _, reply := zcReceive(t, observer, "queue.result"); reply.RequestID != read.RequestID || reply.Code != "" {
		t.Fatal("missing final read")
	}
	for n, tasks := range d.do(t, "tasks", nil).Tasks {
		for area, task := range tasks {
			s := step("inspect", n, area == 1)
			if task.Inputs != len(s.Received) || task.Unsaved != 0 || task.Ended != 0 {
				t.Fatal("writer and child disagree", n, area)
			}
			if (n == 2) != (area == 1) {
				if len(s.Received)+len(s.History)+s.Results != 0 {
					t.Fatal("unrelated area changed", n, area)
				}
				continue
			}
			run := []string{liveA.RunID, liveB.RunID, private}[n]
			text := []string{"main-A", "main-B", "private-C"}[n]
			blocks := []string{Digest(text)}
			if n == 0 {
				blocks = append([]string{strings.SplitN(refs[0], "/", 2)[1]}, blocks...)
			}
			if len(s.Received) != 1 || s.Received[0].ID != run || !slices.Equal(s.Received[0].Blocks, blocks) {
				t.Fatal("wrong CLI input", n, area)
			}
			if n == 2 {
				if s.RunID != private || s.Results != before.Results || !slices.Equal(s.History, before.History) {
					t.Fatal("a phone changed the private turn")
				}
			} else if s.Results != 1 || len(s.History) != 1 || strings.SplitN(s.History[0], "\n", 2)[0] != text {
				t.Fatal("wrong terminal count or native history", n, area, s.Results, len(s.History))
			}
			counts[[]string{"mainA", "mainB", "privateC"}[n]] = len(s.Received)
		}
	}
	d.quit(t)
	app.store.View(func(st State) { counts["direct"], counts["ledger"] = len(st.Commands), len(st.RunLedger) })
	zcEvidence(t, "passed", counts)
}

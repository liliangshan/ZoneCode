// D17 against the real controller. 300 results have waited while the desktop was offline. Everything that has to do with
// counting frames runs ten times as fast on both sides, so ten minutes of traffic take one. Only the clocks are faster: a
// disk or a busy computer counts tenfold here.
package control

import (
	"encoding/json"
	"maps"
	"net"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/gorilla/websocket"
)

const zcFast = 10

// zcHurry lets the controller's own limiter run on a faster clock, by making its entries older. The desktop gets the times in
// the greeting accordingly.
func zcHurry(t *testing.T, app *Server) {
	stop, stopped := make(chan struct{}), make(chan struct{})
	t.Cleanup(func() { close(stop); <-stopped })
	begun, done := time.Now(), int64(0)
	go func() {
		defer close(stopped)
		for {
			select {
			case <-stop:
				return
			case <-time.After(2 * time.Millisecond):
			}
			due := time.Since(begun).Milliseconds() * (zcFast - 1)
			app.mu.Lock()
			for _, times := range app.attempts {
				for i := range times {
					times[i] -= due - done
				}
			}
			app.mu.Unlock()
			done = due
		}
	}()
}

func zcScaled(raw []byte) []byte {
	var hello map[string]any
	if json.Unmarshal(raw, &hello) != nil {
		return raw
	}
	budget, _ := hello["frameBudget"].(map[string]any)
	for _, name := range []string{"windowMs", "nextAvailableInMs", "fullyReleasedInMs"} {
		if ms, ok := budget[name].(float64); ok {
			budget[name] = int64((ms + zcFast - 1) / zcFast) // A time that is not over yet never becomes zero.
		}
	}
	raw, _ = json.Marshal(hello)
	return raw
}

// Retain only the correlation fields for comparing one reader with the ledger.
type zcNotice struct {
	computer, path, area, chat, target, queue, item, status string
	version, at                                             int64
	count                                                   int
}

// zcCaller is a page that asks without waiting. What it hears is sorted by a reader of its own.
type zcCaller struct {
	conn      *websocket.Conn
	mu        sync.Mutex
	answers   map[string]Frame
	revisions map[string]string
	notices   map[string]zcNotice // Finished tasks that this page was told about.
	busy      int
}

func zcCall(t *testing.T, conn *websocket.Conn) *zcCaller {
	c := &zcCaller{conn: conn, answers: map[string]Frame{}, revisions: map[string]string{}, notices: map[string]zcNotice{}}
	_ = conn.SetReadDeadline(time.Time{})
	done := make(chan struct{})
	t.Cleanup(func() { _ = conn.Close(); <-done })
	go func() {
		defer close(done)
		for {
			var f Frame
			if conn.ReadJSON(&f) != nil {
				return
			}
			c.mu.Lock()
			switch {
			case f.Type == "run.completed":
				c.notices[f.RunID] = zcNotice{
					computer: f.ComputerID, path: f.WorkspacePath, area: f.ChatArea, chat: f.ConversationID,
					target: f.Target, version: f.TargetVersion, queue: f.QueueID, item: f.ItemID,
					status: f.Status, at: f.OccurredAt, count: c.notices[f.RunID].count + 1,
				}
			case f.RequestID != "":
				if f.Code == "BUSY" {
					c.busy++
				}
				if f.ViewRevision != "" {
					c.revisions[Scope(f.WorkspacePath, f.ChatArea)] = f.ViewRevision
				}
				c.answers[f.RequestID] = f
			}
			c.mu.Unlock()
		}
	}()
	return c
}

func (c *zcCaller) ask(t *testing.T, chat zcWord, op map[string]any) string {
	t.Helper()
	c.mu.Lock()
	revision := c.revisions[zcChat(chat)]
	c.mu.Unlock()
	f := Frame{Type: "queue.request", ComputerID: chat.ComputerID, WorkspacePath: chat.WorkspacePath, ChatArea: chat.ChatArea,
		ConversationID: chat.ConversationID, Target: chat.Target, TargetVersion: chat.TargetVersion, Epoch: chat.Epoch, CSRF: "csrf",
		RequestID: ID(), ViewRevision: revision}
	f.Queue, _ = json.Marshal(op)
	zcSend(t, c.conn, f)
	return f.RequestID
}

// hear waits for one answer. A code means that nothing was done.
func (c *zcCaller) hear(t *testing.T, id string) (f Frame, out struct {
	Snapshot struct {
		QueueID string
		Version int64
	}
	Receipt      struct{ ItemID string }
	ItemRevision int64
}) {
	t.Helper()
	zcUntil(t, "an answer for the phone", func() bool {
		c.mu.Lock()
		defer c.mu.Unlock()
		var ok bool
		f, ok = c.answers[id]
		delete(c.answers, id)
		return ok
	})
	if f.Queue != nil && json.Unmarshal(f.Queue, &out) != nil {
		t.Fatal("unreadable answer")
	}
	return f, out
}

func TestZoneCodeBacklog(t *testing.T) {
	const shared, results = 3, 300
	app, server, _ := fixture(t)
	zcHurry(t, app)
	wire := zcListen(t, server)
	var losing sync.Mutex
	saved, lost := map[string]bool{}, 0
	wire.change = func(w zcWord) []byte {
		losing.Lock()
		defer losing.Unlock()
		switch {
		case w.Type == "hello":
			return zcScaled(w.raw)
		case w.Type == "queue.saved" && !saved[w.RunID]:
			saved[w.RunID] = true
			if len(saved)%13 == 5 {
				lost++
				return nil // This receipt never arrives.
			}
		}
		return w.raw
	}
	d := zcStartDesktop(t, wire.server.Listener.Addr().(*net.TCPAddr).Port, "remote::hub::tests::controller::controller_connection")
	projects := d.do(t, "start", map[string]any{"root": t.TempDir(), "projects": shared, "fast": zcFast}).Projects
	d.until(t, "online")
	counts := map[string]int{"folders": shared, "refused": 0}
	work := func(kind string, project int, more map[string]any) zcSeen {
		t.Helper()
		step := map[string]any{"project": project}
		for name, value := range more {
			step[name] = value
		}
		return d.do(t, kind, step)
	}
	zcUntil(t, "the lists of the account", func() bool { return d.do(t, "look", nil).Checked })
	for n := range shared {
		work("observe", n, nil)
		if seen := work("authorize", n, nil); seen.Problem != "" {
			t.Fatal("the folder was not granted", seen.Problem)
		}
	}
	var open zcOpen
	opened := func(what string, old *Peer) {
		t.Helper()
		zcUntil(t, what, func() bool {
			open = zcLook(t, app)
			if open.host == nil || open.host == old || len(open.mounts) != shared || open.routes != 2*shared {
				return false
			}
			// A published route is not proof that the registration crossed the wire.
			// Require the matching acknowledgement for both areas in this epoch.
			statuses := map[string]zcWord{}
			confirmed := map[string]bool{}
			wire.mu.Lock()
			defer wire.mu.Unlock()
			for _, w := range wire.words {
				if w.Epoch != open.host.epoch || w.RequestID == "" {
					continue
				}
				if w.desktop && w.Type == "workspace.status" && w.RemoteQueueV1 {
					statuses[w.RequestID] = w
				}
				if !w.desktop && w.Type == "queue.registered" {
					s, ok := statuses[w.RequestID]
					if ok && w.mountProof == s.mountProof && w.Seq == s.Seq && queueRouteOf(w.Frame) == queueRouteOf(s.Frame) {
						confirmed[zcChat(s)] = true
					}
				}
			}
			for _, project := range projects {
				for _, area := range []string{"main", "parallel"} {
					if !confirmed[Scope(project.Path, area)] {
						return false
					}
				}
			}
			counts["registeredAreas"] += len(confirmed)
			return true
		})
	}
	opened("three open folders", nil)
	// chat is the last registered state of one chat on the current connection.
	chat := func(project int, area string) zcWord {
		t.Helper()
		said := wire.find(true, "workspace.status", func(w zcWord) bool {
			return w.WorkspacePath == projects[project].Path && w.ChatArea == area && w.RemoteQueueV1 && w.Epoch == open.host.epoch
		})
		if len(said) == 0 {
			t.Fatal("this chat was never registered")
		}
		return said[len(said)-1]
	}
	unsaved := func() (left int) {
		for _, tasks := range d.do(t, "tasks", nil).Tasks {
			left += tasks[0].Unsaved + tasks[1].Unsaved
		}
		return left
	}

	// B has no results of its own. Whatever is asked there must not wait for those of the others.
	d.act(t, "disconnect")
	for _, project := range []int{0, 2} {
		work("seed", project, map[string]any{"count": results / 2})
	}
	if unsaved() != results {
		t.Fatal("the results are not waiting")
	}
	phones := [3]*zcCaller{}
	for i := range phones {
		phones[i] = zcCall(t, dial(t, server, ""))
	}
	first := open.host
	d.act(t, "connect")
	opened("the folders open again", first)

	// Two phones look at A and C again and again. The third one edits messages of B, and starts and stops a task there.
	writer := phones[2]
	change := func(area string, op map[string]any) (string, string, int64) {
		t.Helper()
		start := time.Now()
		target := chat(1, area)
		id := writer.ask(t, target, op)
		f, out := writer.hear(t, id)
		if f.Code == "QUEUE_OUTCOME_UNKNOWN" {
			// Never replay an ambiguous operation. Only counts, not identifiers, leave the fixture.
			match := func(w zcWord) bool { return w.RequestID == id }
			asked := wire.find(false, "queue.request", match)
			replies := wire.find(true, "queue.reply", match)
			ended := wire.find(true, "queue.ended", func(w zcWord) bool { return w.RunID == op["runId"] })
			wire.mu.Lock()
			connections := wire.opened
			wire.mu.Unlock()
			t.Fatalf("unconfirmed %s: forwarded=%d replies=%d ended=%d elapsedMs=%d connections=%d sameHost=%t",
				op["op"], len(asked), len(replies), len(ended), time.Since(start).Milliseconds(), connections, zcLook(t, app).host == open.host)
		}
		if f.Code == "" {
			if f.Type != "queue.result" || queueRouteOf(f) != queueRouteOf(target.Frame) || f.ViewRevision == "" {
				t.Fatal("a change returned on the wrong route")
			}
			counts["changes"]++
		}
		return f.Code, out.Receipt.ItemID, out.ItemRevision
	}
	queueOf := func(area string) (string, int64) {
		t.Helper()
		for { // The desktop may be asked for too much at the moment.
			f, out := writer.hear(t, writer.ask(t, chat(1, area), map[string]any{"op": "read"}))
			if f.Code == "" {
				return out.Snapshot.QueueID, out.Snapshot.Version
			}
			if f.Code != "BUSY" {
				t.Fatal("the queue could not be read", f.Code)
			}
			time.Sleep(50 * time.Millisecond)
		}
	}
	look := func() {
		for i, target := range []struct {
			project int
			area    string
		}{{0, "main"}, {0, "parallel"}, {2, "main"}, {2, "parallel"}} {
			phones[i%2].ask(t, chat(target.project, target.area), map[string]any{"op": "read"})
			counts["looks"]++
		}
	}
	// make repeats a change for as long as there is too much to do.
	make := func(area string, op map[string]any) (item string) {
		t.Helper()
		for {
			code, item, _ := change(area, op)
			if code == "" {
				return item
			}
			if code != "BUSY" {
				t.Fatal("a change was refused", op["op"], code)
			}
			counts["refused"]++
			time.Sleep(50 * time.Millisecond)
		}
	}
	queue, version := queueOf("parallel")
	make("parallel", map[string]any{"op": "pause", "queueId": queue, "queueVersion": version})
	slowest := time.Duration(0)
	stopped := map[string]string{} // Original execution -> the item returned on submit.
	stopOne := func() {
		t.Helper()
		queue, _ := queueOf("main")
		item := make("main", map[string]any{"op": "submit", "queueId": queue, "submissionId": ID(), "draftRevision": 1, "prompt": "work"})
		run := ""
		zcUntil(t, "a new running task", func() bool {
			run = chat(1, "main").RunID
			_, previous := stopped[run]
			return run != "" && !previous
		})
		if item == "" {
			t.Fatal("missing submit receipt")
		}
		for code := "QUEUE_CONFLICT"; code != ""; { // The queue may have changed since the page has read it.
			if code != "QUEUE_CONFLICT" {
				t.Fatal("the task was not stopped", code)
			}
			queue, version := queueOf("main")
			begun := time.Now()
			code, _, _ = change("main", map[string]any{"op": "stop", "queueId": queue, "queueVersion": version, "runId": run})
			slowest = max(slowest, time.Since(begun))
		}
		stopped[run] = item
		counts["stopped"]++
	}
	begun, cut := time.Now(), false
	for left := results; left > 0; time.Sleep(40 * time.Millisecond) {
		if time.Since(begun) > 4*time.Minute {
			t.Fatal("not everything was reported", left)
		}
		look()
		item := make("parallel", map[string]any{"op": "submit", "queueId": queue, "submissionId": ID(), "draftRevision": 1, "prompt": "first"})
		for revision, op := range []string{"begin", "save", "remove"} {
			next := map[string]any{"op": op, "queueId": queue, "itemId": item, "itemRevision": revision + 1}
			if op == "save" {
				next["prompt"] = "second"
			}
			make("parallel", next)
			look()
		}
		if left = unsaved(); counts["stopped"] == 0 && left < results-40 || counts["stopped"] == 1 && cut && left < 100 {
			stopOne()
			left = unsaved()
		}
		if !cut && left < results/2 {
			cut = true
			old := open.host
			wire.cut()
			opened("the folders on another connection", old)
			// The page notices the other connection and reads again.
			queueOf("parallel")
		}
	}
	// Nothing was sent more often than the controller allows, and nobody was told twice.
	if slowest > time.Second {
		t.Fatal("a stop had to wait", slowest)
	}
	// Equal totals alone cannot tell a missing result from an unrelated one.
	// Wait for both readers, then compare the complete execution set with
	// the committed ledger, not just the faster reader's count.
	zcUntil(t, "a notice for every result on both readers", func() bool {
		for _, phone := range phones[:2] {
			phone.mu.Lock()
			n := len(phone.notices)
			phone.mu.Unlock()
			if n < results+counts["stopped"] {
				return false
			}
		}
		return true
	})
	// Count real child inputs in all six areas. A ledger alone could hide a second
	// execution, or a historical result delivered to a child after reconnect.
	remaining := maps.Clone(stopped)
	counts["otherInputs"] = 0
	tasks := d.do(t, "tasks", nil).Tasks
	if len(tasks) != shared {
		t.Fatal("missing project input counts")
	}
	for project, pair := range tasks {
		for area, task := range pair {
			child := work("inspect", project, map[string]any{"parallel": area == 1})
			if task.Inputs != len(child.Received) || task.Unsaved != 0 || task.Ended != 0 {
				t.Fatal("child and writer disagree or a report is outstanding")
			}
			if project != 1 || area != 0 {
				counts["otherInputs"] += task.Inputs
				continue
			}
			for _, input := range child.Received {
				if _, ok := remaining[input.ID]; !ok {
					t.Fatal("unexpected or repeated child input")
				}
				delete(remaining, input.ID)
				counts["childInputs"]++
			}
		}
	}
	if len(remaining) != 0 || counts["otherInputs"] != 0 {
		t.Fatal("missing or misrouted child input")
	}
	d.quit(t)
	zcUntil(t, "an end of the connection", func() bool { return zcLook(t, app).host == nil })
	// Compare each viewer with the actual committed route, item and outcome;
	// never accept an unrelated execution merely because totals balance.
	ledger := map[string]runReceipt{}
	app.store.View(func(st State) {
		counts["ledger"] = len(st.RunLedger)
		for _, row := range st.RunLedger {
			ledger[row.Execution] = row
		}
	})
	if len(ledger) != results+counts["stopped"] || len(ledger) != counts["ledger"] {
		t.Fatal("missing or repeated execution in ledger")
	}
	for run, item := range stopped {
		r := ledger[run]
		if r.Item != item || r.Path != projects[1].Path || r.Area != "main" || r.Status != "cancelled" {
			t.Fatal("stop did not settle the original task")
		}
		counts["cancelled"]++
	}
	for _, phone := range phones[:2] {
		phone.mu.Lock()
		observed := maps.Clone(phone.notices)
		counts["busy"] += phone.busy
		phone.mu.Unlock()
		if len(observed) != len(ledger) {
			t.Fatal("reader received a different set of results")
		}
		for run, r := range ledger {
			n := observed[run]
			if n.count != 1 || n.computer != r.Computer || n.path != r.Path || n.area != r.Area || n.chat != r.Conversation ||
				n.target != r.Target || n.version != r.Version || n.queue != r.Queue || n.item != r.Item || n.status != r.Status || n.at != r.OccurredAt {
				t.Fatal("missing, duplicate or misrouted result")
			}
		}
		counts["notices"] += len(observed)
	}
	if len(wire.find(false, "error", nil)) != 0 {
		t.Fatal("the controller has refused a message of the desktop")
	}

	window := 60500 * time.Millisecond / zcFast
	peak := func(match func(zcWord) bool) (most int) {
		times := []time.Time{}
		wire.mu.Lock()
		for _, w := range wire.words {
			if w.desktop && match(w) {
				times = append(times, w.at)
			}
		}
		wire.mu.Unlock()
		for from, to := 0, 0; to < len(times); to++ {
			for times[to].Sub(times[from]) >= window {
				from++
			}
			most = max(most, to-from+1)
		}
		return most
	}
	kinds := map[string]string{}
	for _, w := range wire.find(false, "queue.request", nil) {
		var queue struct{ Op string }
		_ = json.Unmarshal(w.Queue, &queue)
		switch {
		case stopsWork(queue.Op):
			kinds[w.RequestID] = "stop"
		case readsQueue(queue.Op):
			kinds[w.RequestID] = "look"
		default:
			kinds[w.RequestID] = "change"
		}
	}
	for _, kind := range []string{"look", "change", "stop"} {
		counts[kind+"Peak"] = peak(func(w zcWord) bool { return w.Type == "queue.reply" && kinds[w.RequestID] == kind })
	}
	for name, kind := range map[string]string{"statusPeak": "workspace.status", "resultPeak": "queue.ended"} {
		counts[name] = peak(func(w zcWord) bool { return w.Type == kind })
	}
	counts["peak"] = peak(func(zcWord) bool { return true })

	// Every chat was registered again in time, on every connection, whatever else was going on.
	last, silence := map[string]zcWord{}, time.Duration(0)
	air, most, together := map[string]zcWord{}, 0, 0
	wire.mu.Lock()
	reported := map[string]int{}
	for _, w := range wire.words {
		switch {
		case w.desktop && (w.Type == "workspace.status" || w.Type == "workspace.heartbeat"):
			rows := []Frame{w.Frame}
			if w.Type == "workspace.heartbeat" {
				var part struct{ Items []Frame }
				if json.Unmarshal(w.raw, &part) != nil || len(part.Items) == 0 {
					wire.mu.Unlock()
					t.Fatal("missing renewal members")
				}
				rows = part.Items
			}
			for _, row := range rows {
				key := Scope(row.WorkspacePath, row.ChatArea)
				if earlier, ok := last[key]; ok && earlier.Epoch == w.Epoch {
					silence = max(silence, w.at.Sub(earlier.at))
				}
				last[key] = w
			}
		case w.desktop && w.Type == "queue.ended":
			reported[w.RunID]++
			air[w.RunID] = w
			here, all := 0, 0
			for _, sent := range air {
				if w.at.Sub(sent.at) < 5*time.Second/zcFast {
					all++
					if sent.WorkspacePath == w.WorkspacePath {
						here++
					}
				}
			}
			most, together = max(most, here), max(together, all)
		case w.Type == "queue.saved":
			delete(air, w.RunID)
		case w.Type == "hello":
			clear(air)
		}
	}
	counts["connections"] = wire.opened
	limited := strings.Count(strings.Join(wire.said, "\n"), "RATE_LIMITED")
	wire.mu.Unlock()
	if silence >= 90*time.Second/zcFast || limited != 0 {
		t.Fatal("a registration ran out", silence, limited)
	}
	if most > 2 {
		t.Fatal("too many results of one folder on their way", most)
	}
	for _, times := range reported {
		counts["reports"] += times
	}
	losing.Lock()
	counts["results"], counts["lost"], counts["onTheirWay"], counts["together"] = len(reported), lost, most, together
	losing.Unlock()
	app.store.View(func(st State) {
		counts["direct"] = len(st.Commands)
	})
	counts["stopMs"], counts["silenceMs"] = int(slowest.Milliseconds())*zcFast, int(silence.Milliseconds())*zcFast
	zcEvidence(t, "passed", counts)
}

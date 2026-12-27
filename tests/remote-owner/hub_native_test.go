// The Go side only forwards actual controller frames over the isolated test pipe.
package control

import (
	"bufio"
	"encoding/json"
	"fmt"
	"net/url"
	"strings"
	"testing"
	"time"

	"github.com/gorilla/websocket"
)

// queue.request is created by a viewer, but only the opaque bytes actually
// forwarded by the controller may enter Registration::handle on the Rust side.
type zcForwarded struct {
	Frame
	Deadline int64 `json:"deadline"`
}

type zcHubBridge struct {
	app     *Server
	host    *websocket.Conn
	viewers [2]*websocket.Conn
	epoch   string
	routes  map[int]Frame
	pending map[string]zcForwarded
	items   map[int]string
	runs    map[string]bool
	shared  [2]string
	counts  map[string]int
	remount *zcRemount
}

// zcRemount keeps what was on its way while the client closed project A and opened it again on the same connection.
type zcRemount struct {
	frames    map[string]json.RawMessage // The client's own frames of the first opening, by type.
	revisions map[int]string             // What each viewer read last, by lane.
}

func zcHubRaw(t *testing.T, c *websocket.Conn, kind string) ([]byte, Frame) {
	t.Helper()
	if err := c.SetReadDeadline(time.Now().Add(4 * time.Second)); err != nil {
		t.Fatal(err)
	}
	for range 64 {
		var raw json.RawMessage
		if err := c.ReadJSON(&raw); err != nil {
			t.Fatalf("waiting for %s: %v", kind, err)
		}
		var f Frame
		if err := json.Unmarshal(raw, &f); err != nil {
			t.Fatal(err)
		}
		if f.Type == kind {
			return raw, f
		}
		if f.Type != "workspace.changed" && f.Type != "computer.changed" {
			t.Fatalf("expected %s, got %s (%s)", kind, f.Type, f.Code)
		}
	}
	t.Fatal("excess notifications")
	return nil, Frame{}
}

func (b *zcHubBridge) status(t *testing.T, lane int, raw json.RawMessage) []byte {
	t.Helper()
	var r Frame
	if json.Unmarshal(raw, &r) != nil || r.Type != "workspace.status" || r.RequestID == "" || !r.Ready || !r.RemoteQueueV1 ||
		r.ChatArea != []string{"main", "parallel"}[lane%2] || (lane%2 == 0 && r.ConversationID != "main") {
		t.Fatal("unexpected hub registration")
	}
	r.Epoch = b.epoch
	for i, prior := range b.routes {
		if (i/2 == lane/2) != (prior.WorkspacePath == r.WorkspacePath) || (i == lane && queueRouteOf(prior) != queueRouteOf(r)) {
			t.Fatal("registration changed project")
		}
	}
	zcSend(t, b.host, raw)
	ack, f := zcHubRaw(t, b.host, "queue.registered")
	if queueRouteOf(f) != queueRouteOf(r) || f.RequestID != r.RequestID || f.Seq != r.Seq {
		t.Fatal("unmatched registration")
	}
	if m := b.remount; m != nil && lane == 0 {
		if m.frames[r.Type] == nil {
			m.frames[r.Type] = append(json.RawMessage(nil), raw...)
		} else if b.counts["firstSeq"] == 0 {
			b.counts["firstSeq"] = int(r.Seq)
		}
	}
	b.routes[lane] = r
	return ack
}

func (b *zcHubBridge) request(t *testing.T, lane int, body json.RawMessage) []byte {
	t.Helper()
	var op queueIntent
	if _, ok := b.routes[lane]; !ok || json.Unmarshal(body, &op) != nil {
		t.Fatal("missing registered target or operation")
	}
	viewer := b.viewers[lane/2]
	id := ID()
	if op.Op == "submit" {
		id = b.shared[lane%2]
	}
	f := b.ask(lane, id, body)
	if b.remount != nil && op.Op != "read" {
		f.ViewRevision = b.remount.revisions[lane]
	}
	zcSend(t, viewer, f)
	raw, got := zcHubRaw(t, b.host, f.Type)
	if got.RequestID != id || queueRouteOf(got) != queueRouteOf(f) || got.BrowserID == "" || got.RelayID == "" {
		t.Fatal("wrong viewer or route")
	}
	for _, held := range b.pending {
		if b.remount != nil {
			break // Two different requests wait there on purpose.
		}
		if held.RequestID != got.RequestID || held.BrowserID == got.BrowserID || held.RelayID == got.RelayID {
			t.Fatal("same-ID requests must have independent relay and viewer IDs")
		}
		b.counts["collisions"]++
	}
	var forwarded zcForwarded
	if json.Unmarshal(raw, &forwarded) != nil || forwarded.Deadline <= NowMS() {
		t.Fatal("missing or expired forwarded deadline")
	}
	b.pending[got.RelayID] = forwarded
	if op.Op == "submit" && b.remount == nil {
		b.counts["deliveries"]++
		zcSend(t, viewer, f)
		_, dup := zcHubRaw(t, viewer, "error")
		if dup.Code != "BUSY" || dup.RequestID != id {
			t.Fatal("duplicate request was not rejected")
		}
		b.counts["busy"]++
	}
	return raw
}

func (b *zcHubBridge) reply(t *testing.T, f Frame, raw json.RawMessage) []byte {
	t.Helper()
	req, ok := b.pending[f.RelayID]
	if !ok || req.RequestID != f.RequestID || req.BrowserID != f.BrowserID || queueRouteOf(req.Frame) != queueRouteOf(f) || f.Code != "" {
		t.Fatal("uncorrelated Rust reply")
	}
	delete(b.pending, f.RelayID)
	lane := -1
	for i, route := range b.routes {
		if queueRouteOf(route) == queueRouteOf(req.Frame) {
			lane = i
		}
	}
	if lane < 0 {
		t.Fatal("no matching lane")
	}
	zcSend(t, b.host, raw)
	result, ack := zcHubRaw(t, b.viewers[lane/2], "queue.result")
	if ack.RequestID != f.RequestID || ack.Code != "" || queueRouteOf(ack) != queueRouteOf(req.Frame) {
		b.counts["misrouted"]++
		t.Fatal("response sent to another viewer")
	}
	if b.remount != nil {
		if ack.ViewRevision == "" {
			t.Fatal("the viewer was not told which mount it read")
		}
		b.remount.revisions[lane] = ack.ViewRevision
	}
	var op queueIntent
	if json.Unmarshal(req.Queue, &op) != nil {
		t.Fatal("missing original operation")
	}
	if op.Op == "submit" {
		var out struct {
			Receipt struct{ ItemID, SubmissionID string }
		}
		if json.Unmarshal(ack.Queue, &out) != nil || out.Receipt.ItemID == "" || out.Receipt.SubmissionID != op.SubmissionID {
			t.Fatal("missing committed receipt")
		}
		b.items[lane] = out.Receipt.ItemID
	}
	return result
}

// ask builds a viewer's request for the chat as that viewer knows it.
func (b *zcHubBridge) ask(lane int, id string, body json.RawMessage) Frame {
	r := b.routes[lane]
	return Frame{Type: "queue.request", ComputerID: r.ComputerID, WorkspacePath: r.WorkspacePath, ChatArea: r.ChatArea,
		ConversationID: r.ConversationID, Target: r.Target, TargetVersion: r.TargetVersion, Epoch: b.epoch, CSRF: "csrf", RequestID: id, Queue: body}
}

// receivers counts the chats of one project that may receive work now, through the given mount.
func (b *zcHubBridge) receivers(project int, mount string) (n int) {
	b.app.mu.Lock()
	defer b.app.mu.Unlock()
	for lane := project * 2; lane < project*2+2; lane++ {
		r := b.routes[lane]
		key := Scope(r.ComputerID, r.WorkspacePath, r.ChatArea, r.ConversationID)
		if p := b.app.owners[key]; p != nil && p.epoch == b.epoch && p.routes[key] != nil && p.routes[key].MountID == mount {
			n++
		}
	}
	return n
}

// mounted passes an attach or a detach on. Closing A answers everything that still waited for it, and only for it.
func (b *zcHubBridge) mounted(t *testing.T, kind string, raw json.RawMessage) []byte {
	t.Helper()
	reply := zcMount(t, b.host, raw)
	b.counts[strings.TrimPrefix(kind, "workspace.")]++
	m := b.remount
	if m == nil {
		return reply
	}
	if m.frames[kind] == nil {
		m.frames[kind] = append(json.RawMessage(nil), raw...)
	}
	if kind == "workspace.detach" {
		if b.receivers(0, "1") != 0 || b.receivers(1, "1") != 2 {
			t.Fatal("closing A changed the wrong project")
		}
		for range len(b.pending) {
			_, ended := zcHubRaw(t, b.viewers[0], "queue.result")
			if ended.Code != "QUEUE_OUTCOME_UNKNOWN" || ended.WorkspacePath != b.routes[0].WorkspacePath {
				t.Fatal("a request to the closed project was not ended")
			}
			b.counts["pendingEnded"]++
		}
		b.pending = map[string]zcForwarded{}
	}
	return reply
}

// late sends the frames of A's first opening again, now that A is open a second time. Their numbers are as high as a
// client could make them. The viewer repeats a change with what it knew about that opening.
func (b *zcHubBridge) late(t *testing.T, reply json.RawMessage) {
	t.Helper()
	m, change := b.remount, func(raw json.RawMessage, with map[string]any) map[string]any {
		var fields map[string]any
		if json.Unmarshal(raw, &fields) != nil || fields["mountId"] != "1" {
			t.Fatal("not a frame of the first opening")
		}
		for name, value := range with {
			fields[name] = value
		}
		return fields
	}
	for _, frame := range []map[string]any{
		change(m.frames["workspace.status"], map[string]any{"seq": 9000, "requestId": ID()}),
		change(m.frames["workspace.attach"], nil),
		change(m.frames["workspace.detach"], nil),
		change(reply, nil),
	} {
		zcSend(t, b.host, frame)
		var answer hostFrame
		kind := "error"
		if strings.HasSuffix(frame["type"].(string), "tach") {
			kind = frame["type"].(string) + "ed"
		}
		raw, _ := zcHubRaw(t, b.host, kind)
		if json.Unmarshal(raw, &answer) != nil || answer.Code != "STALE_MOUNT" || answer.MountID != "1" || answer.RequestID != frame["requestId"] {
			t.Fatal("a late frame was not refused", frame["type"], answer.Code)
		}
		b.counts["lateRejected"]++
	}
	if b.receivers(0, "2") != 1 || b.receivers(1, "1") != 2 {
		t.Fatal("a late frame changed a mount")
	}
	pause := json.RawMessage(fmt.Sprintf(`{"op":"pause","queueId":%q,"queueVersion":1}`, strings.Repeat("a", 64)))
	for revision, code := range map[string]string{m.revisions[0]: "STALE_TARGET", "": "VIEW_UPGRADE_REQUIRED"} {
		f := b.ask(0, ID(), pause)
		f.ViewRevision = revision
		zcSend(t, b.viewers[0], f)
		if _, refused := zcHubRaw(t, b.viewers[0], "error"); refused.Code != code || refused.RequestID != f.RequestID {
			t.Fatal("a change for the first opening was not refused", refused.Code)
		}
		b.counts["viewRejected"]++
	}
}

func zcRunHub(t *testing.T, scenario string) map[string]int {
	t.Helper()
	app, server, _ := fixture(t)
	endpoint, err := url.Parse(server.URL)
	if err != nil {
		t.Fatal(err)
	}
	const projects = 2
	remount := scenario == "remount"
	pipe, native := zcStartNative(t, endpoint, "runtime::tests::fifo::hub::controller_hub_"+scenario)
	counts := map[string]int{"direct": 0, "misrouted": 0}
	b := zcHubBridge{app: app, counts: counts, shared: [2]string{ID(), ID()},
		pending: map[string]zcForwarded{}, items: map[int]string{}, runs: map[string]bool{}}
	if remount {
		b.remount = &zcRemount{frames: map[string]json.RawMessage{}, revisions: map[int]string{}}
	}
	for i := range b.viewers {
		b.viewers[i] = dial(t, server, "")
	}
	scanner := bufio.NewScanner(pipe)
	for scanner.Scan() {
		var msg struct {
			Type, ItemID, RunID           string
			Lane, Saved, Inputs, Terminal int
			Body, Queue                   json.RawMessage
		}
		raw := scanner.Bytes()
		if json.Unmarshal(raw, &msg) != nil || msg.Lane < 0 || msg.Lane >= projects*2 {
			t.Fatal("invalid adapter frame")
		}
		var response []byte
		switch msg.Type {
		case "open":
			if b.host != nil {
				t.Fatal("overlapping host")
			}
			b.host = zcHostSocket(t, endpoint.Host, raw)
			response, _ = zcHubRaw(t, b.host, "hello")
			b.epoch, b.routes = zcMounted(t, response, b.epoch), map[int]Frame{}
			counts["opens"]++
		case "workspace.attach", "workspace.detach":
			response = b.mounted(t, msg.Type, raw)
		case "status":
			response = b.status(t, msg.Lane, msg.Body)
			if remount && counts["lateRejected"] > 0 && msg.Lane == 2 {
				counts["bRenewed"]++
			}
		case "late":
			if !remount || b.routes[2].Seq != 103 || counts["firstSeq"] != 104 || counts["pendingEnded"] != 2 {
				t.Fatal("A was not closed and opened again after B's last status")
			}
			b.late(t, msg.Body)
			response = []byte(`{}`)
		case "request":
			response = b.request(t, msg.Lane, msg.Queue)
		case "queue.reply":
			var f Frame
			if json.Unmarshal(raw, &f) != nil {
				t.Fatal("invalid reply")
			}
			response = b.reply(t, f, raw)
			if remount && counts["lateRejected"] > 0 {
				counts[map[bool]string{true: "aReplies", false: "bReplies"}[f.WorkspacePath == b.routes[0].WorkspacePath]]++
			}
		case "editChecked":
			if !remount || msg.Lane != 2 || msg.ItemID == "" || b.items[2] != msg.ItemID {
				t.Fatal("wrong paused edit")
			}
			delete(b.items, msg.Lane)
			counts["editChecked"]++
			response = []byte(`{}`)
		case "verified":
			if msg.ItemID == "" || b.items[msg.Lane] != msg.ItemID || msg.RunID == "" || b.runs[msg.RunID] || msg.Saved != 1 || msg.Inputs != 1 || msg.Terminal != 1 {
				t.Fatal("native per-lane evidence mismatch")
			}
			delete(b.items, msg.Lane)
			b.runs[msg.RunID] = true
			counts["saved"] += msg.Saved
			counts["terminal"] += msg.Terminal
			counts[fmt.Sprintf("lane%dInputs", msg.Lane)] += msg.Inputs
			response = []byte(`{}`)
		case "close":
			if b.host == nil || len(b.pending) != 0 {
				t.Fatal("missing host or outstanding viewer request")
			}
			owners, viewers := 0, 0
			app.mu.Lock()
			for _, p := range app.peers {
				if p.computer == "" {
					viewers++
				} else {
					owners++
				}
			}
			counts["routes"] = len(app.owners)
			app.mu.Unlock()
			if owners != 1 || viewers != 2 || counts["routes"] != len(b.routes) {
				t.Fatal("unexpected controller topology")
			}
			counts["owners"], counts["viewers"] = owners, viewers
			_ = b.host.Close()
			b.host = nil
			until := time.Now().Add(3 * time.Second)
			for {
				app.mu.Lock()
				closed := len(app.owners) == 0 && len(app.peers) == 2
				app.mu.Unlock()
				if closed {
					break
				}
				if time.Now().After(until) {
					t.Fatal("stale controller connection")
				}
				time.Sleep(time.Millisecond)
			}
			counts["closes"]++
			response = []byte(`{"closed":true}`)
		default:
			t.Fatal("unexpected hub instruction", msg.Type)
		}
		if _, err = fmt.Fprintf(pipe, "%s\n", response); err != nil {
			t.Fatal(err)
		}
	}
	if err := scanner.Err(); err != nil {
		t.Fatal("adapter interrupted", err)
	}
	counts["mainInputs"], counts["parallelInputs"] = native.projectInputs(t, projects)
	if b.host != nil || len(b.items) != 0 {
		t.Fatal("incomplete native hub scenario")
	}
	app.store.View(func(st State) { counts["direct"] = len(st.Commands) })
	return counts
}

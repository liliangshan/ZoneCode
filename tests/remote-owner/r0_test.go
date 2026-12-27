// Legacy control-plane baselines. No real SQL connection or application process.
package control

import (
	"context"
	"encoding/json"
	"os"
	"sync"
	"testing"
	"time"
)

// Only A's changed status goes through the barrier. The other initial
// registrations, presence writes and subsequent closes are not delayed.
type zcSlowRepository struct {
	Repository
	key      string
	entered  chan time.Time
	release  chan struct{}
	finished chan time.Duration
}

func (r *zcSlowRepository) SaveDirectoryStatus(ctx context.Context, d directoryStatus) error {
	if d.key == r.key && d.old.Seq == 1 && d.next.Seq == 2 {
		start := time.Now()
		r.entered <- start
		defer func() { r.finished <- time.Since(start) }()
		select {
		case <-r.release:
		case <-ctx.Done():
			return ctx.Err()
		}
	}
	return r.Repository.SaveDirectoryStatus(ctx, d)
}

func TestZoneCodeR0SlowWrite(t *testing.T) {
	app, server, _ := fixture(t)
	var routes []Frame
	for _, suffix := range []string{"a", "b", "c"} {
		r := zcRouteFor("file:///fixture/slow-"+suffix, "main", "main", 1)
		zcBind(t, server, r)
		routes = append(routes, r)
	}
	a, b, c := routes[0], routes[1], routes[2]
	key := func(r Frame) string { return Scope(r.ComputerID, r.WorkspacePath, r.ChatArea, r.ConversationID) }
	// Install before any WS reader or writer starts. The repository is owned
	// exclusively by this disposable fixture for the duration of the test.
	gate := &zcSlowRepository{Repository: app.store.repo, key: key(a), entered: make(chan time.Time, 1), release: make(chan struct{}), finished: make(chan time.Duration, 1)}
	app.store.repo = gate
	release := sync.OnceFunc(func() { close(gate.release) })
	defer release()
	host, hello := dialWithHello(t, server, "a")
	epoch, _ := hello["epoch"].(string)
	viewer := dial(t, server, "")
	live := true
	b.IsRunning, b.Generating, b.RunID = true, &live, ID()
	for _, route := range []Frame{a, b, c} {
		zcHubStatus(t, host, route, epoch, 1, "")
	}
	status := func(r Frame, seq int64) Frame {
		r.Type, r.Seq, r.Ready, r.RemoteQueueV1, r.RequestID, r.Epoch = "workspace.status", seq, true, true, ID(), epoch
		return r
	}
	a, c = status(a, 2), status(c, 3)
	a.SessionID = "fixture-session-change"
	zcSend(t, host, a)
	var startedSave time.Time
	select {
	case startedSave = <-gate.entered:
	case <-time.After(3 * time.Second):
		t.Fatal("A did not enter repository save")
	}
	counts := map[string]int{"earlyStop": 0, "earlyRenew": 0, "storeLocked": 0, "statusLocked": 0}
	if app.store.mu.TryRLock() {
		app.store.mu.RUnlock()
	} else {
		counts["storeLocked"]++
	}
	if app.statusAdmission.TryLock() {
		app.statusAdmission.Unlock()
	} else {
		counts["statusLocked"]++
	}
	// Use the deployed viewer's task.stop path. This peer returns a correlated
	// protocol ACK, not a claim of CLI cancellation (the backlog case covers that).
	b.Type, b.Epoch, b.RequestID, b.CSRF = "task.stop", epoch, ID(), "csrf"
	b.Generating, b.IsRunning = nil, false
	started := time.Now()
	zcSend(t, viewer, b)
	renewal := time.Now()
	zcSend(t, host, c)
	stillHeld := func() bool {
		select {
		case <-gate.release:
			return false
		default:
			return true
		}
	}
	for i := range 3 {
		if i == 2 {
			if counts["earlyStop"] != 1 || counts["earlyRenew"] != 1 || counts["saved"] != 0 {
				t.Fatal("expected both siblings and no uncommitted ACK")
			}
			app.store.View(func(st State) {
				if st.Workspaces[key(a)].Seq != 1 || st.Workspaces[key(c)].Seq != c.Seq {
					t.Fatal("early publication or missing renewal")
				}
			})
			// Retain the R0 observation window without using a timer as evidence.
			time.Sleep(time.Until(startedSave.Add(200 * time.Millisecond)))
			release()
		}
		got := zcRead(t, host)
		switch got.RequestID {
		case a.RequestID, c.RequestID:
			want := a
			if got.RequestID == c.RequestID {
				want = c
			}
			if got.Type != "queue.registered" || queueRouteOf(got) != queueRouteOf(want) {
				t.Fatal("incorrect slow status ACK")
			}
			if got.RequestID == c.RequestID {
				counts["renewMs"] = int(time.Since(renewal).Milliseconds())
				if stillHeld() {
					counts["earlyRenew"]++
				}
				counts["renewed"]++
			} else {
				counts["saved"]++
			}
		case b.RequestID:
			if got.Type != "task.stop" || got.BrowserID == "" || queueRouteOf(got) != queueRouteOf(b) || got.RunID != b.RunID {
				t.Fatal("wrong stop recipient")
			}
			counts["forwardMs"] = int(time.Since(started).Milliseconds())
			counts["stops"]++
			got.Type = "task.stopAck"
			zcSend(t, host, got)
			_, ack := zcHubRaw(t, viewer, "task.stopResult")
			counts["stopMs"] = int(time.Since(started).Milliseconds())
			if stillHeld() {
				counts["earlyStop"]++
			}
			if ack.RequestID != b.RequestID || ack.RunID != b.RunID || ack.Code != "" || ack.WorkspacePath != b.WorkspacePath || ack.ComputerID != b.ComputerID || ack.ChatArea != b.ChatArea || ack.ConversationID != b.ConversationID || ack.Target != b.Target || ack.TargetVersion != b.TargetVersion {
				t.Fatal("wrong stop result")
			}
			counts["stopAck"]++
		default:
			t.Fatal("unexpected frame in slow-save measurement")
		}
	}
	select {
	case held := <-gate.finished:
		counts["saveMs"] = int(held.Milliseconds())
	case <-time.After(3 * time.Second):
		t.Fatal("repository save did not finish")
	}
	if counts["stopMs"] < counts["forwardMs"] {
		t.Fatal("invalid stop timer")
	}
	app.store.View(func(st State) {
		if st.Workspaces[key(a)].SessionID != a.SessionID || st.Workspaces[key(c)].Seq != c.Seq || st.Workspaces[key(b)].RunID != b.RunID || len(st.Commands) != 0 {
			t.Fatal("unexpected post-save state")
		}
	})
	zcEvidence(t, "passed", counts)
}

// The original spelling remains authoritative for the old wire contract.
func TestZoneCodeR0LegacyRoutes(t *testing.T) {
	raw, err := os.ReadFile("testdata/remote-office-v1.json")
	var fixtures struct {
		Version     int
		Directories []struct{ ID, Platform, URI, Legacy string }
		Pairs       []struct{ Left, Right, Expect string }
		Frames      map[string]json.RawMessage
	}
	if err != nil || json.Unmarshal(raw, &fixtures) != nil || fixtures.Version != 1 {
		t.Fatal("missing v1 fixture")
	}
	counts := map[string]int{"rewritten": 0, "direct": 0}
	spellings := map[string]string{}
	for _, sample := range fixtures.Directories {
		if sample.URI == "" || spellings[sample.ID] != "" {
			t.Fatal("duplicate or empty URI sample")
		}
		spellings[sample.ID] = sample.URI
		ok := ValidatePath(sample.URI) == nil
		if (sample.Legacy == "accept") != ok {
			t.Fatalf("legacy path behaviour changed: %s", sample.ID)
		}
		if ok {
			counts["accepted"]++
		} else {
			counts["rejected"]++
		}
	}
	for _, p := range fixtures.Pairs {
		a, b := spellings[p.Left], spellings[p.Right]
		if a == "" || b == "" || BindingKey(a, "main", "main") == BindingKey(b, "main", "main") || Scope("a", a, "main", "main") == Scope("a", b, "main", "main") {
			t.Fatal("legacy paths no longer distinct")
		}
		counts["distinct"]++
		if p.Expect == "same" {
			counts["splitAliases"]++
		}
	}
	app, server, _ := fixture(t)
	host, hello := dialWithHello(t, server, "a")
	epoch, _ := hello["epoch"].(string)
	for _, capability := range []string{"hostBindingV1", "mountV1", "batchSyncV1", "remoteApprovalV1"} {
		zcLegacyOnly(t, hello, capability)
		counts["absentCapabilities"]++
	}
	if hello["unifiedQueueV1"] != true || hello["remoteResultsV1"] != true || hello["frameBudget"] != nil {
		t.Fatal("legacy greeting changed")
	}
	viewer := dial(t, server, "")
	for _, id := range []string{"drive", "driveEscaped", "literal", "escaped"} {
		route := zcRouteFor(spellings[id], "main", "main", 1)
		zcBind(t, server, route)
		zcHubStatus(t, host, route, epoch, 1, "")
		route.Type, route.CSRF, route.Epoch, route.Queue = "queue.request", "csrf", epoch, json.RawMessage(`{"op":"read"}`)
		zcSend(t, viewer, route)
		_, got := zcHubRaw(t, host, "queue.request")
		if got.RequestID != route.RequestID || queueRouteOf(got) != queueRouteOf(route) {
			t.Fatal("legacy route was rewritten")
		}
		counts["forwarded"]++
		got.Type, got.Queue, got.Code = "queue.reply", nil, "QUEUE_UNAVAILABLE"
		wrong := got
		wrong.RelayID = ID()
		zcSend(t, host, wrong)
		_, rejected := zcHubRaw(t, host, "error")
		if rejected.Code != "STALE_TARGET" || rejected.RequestID != route.RequestID {
			t.Fatal("bad relay accepted")
		}
		counts["wrongRelayRejected"]++
		zcSend(t, host, got)
		_, result := zcHubRaw(t, viewer, "queue.result")
		if result.RequestID != route.RequestID || result.Code != got.Code || queueRouteOf(result) != queueRouteOf(route) {
			t.Fatal("read did not return to original path")
		}
		counts["returned"]++
	}
	for _, name := range []string{"v0Status", "v0Request", "v0Reply", "v0Saved"} {
		var frame Frame
		if json.Unmarshal(fixtures.Frames[name], &frame) != nil || frame.WorkspacePath != spellings["driveEscaped"] || frame.ChatArea != "main" || frame.TargetVersion != 1 {
			t.Fatal("legacy frame contract mismatch")
		}
		if name == "v0Request" {
			if op, err := parseQueueIntent(frame.Queue); err != nil || op.Op != "read" {
				t.Fatal("invalid read intent")
			}
		}
		counts["wireDecoded"]++
	}
	app.store.View(func(st State) { counts["direct"] = len(st.Commands) })
	zcEvidence(t, "passed", counts)
}

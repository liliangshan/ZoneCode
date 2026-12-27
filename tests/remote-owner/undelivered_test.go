// Tasks end while nobody can be told. Until the application gets through again, one of four things has happened: only the
// network was away, somebody else has signed in, the folder went to another application, or the controller has replaced the
// identity of the computer. The application is a real process that signs in by itself, and the controller decides as always.
package control

import (
	"fmt"
	"net"
	"testing"
	"time"
)

func TestZoneCodeUndelivered(t *testing.T) {
	const email, others = "lab@example.invalid", "other@example.invalid"
	l := newHostLab(newOwnershipLab(t, &memoryRepository{state: NewState()}))
	other := ID()
	l.ok(l.store.Update(l.ctx, func(st *State) error {
		u := st.Users[l.user]
		u.Email, u.EmailKey = email, email
		st.Users[u.ID] = u
		st.Users[other] = User{ID: other, Key: other, Email: others, EmailKey: others, Password: labPasswordHash()}
		return nil
	}))
	network := zcOpenNetwork(t, l.server)
	d := zcStartDesktop(t, network.listener.Addr().(*net.TCPAddr).Port, "remote::hub::tests::controller::controller_connection")
	projects := d.do(t, "start", map[string]any{"root": t.TempDir(), "projects": 2, "blank": true}).Projects
	counts := map[string]int{}

	act := func(kind string, details ...map[string]any) {
		t.Helper()
		l.calm()
		if seen := d.act(t, kind, details...); seen.Problem != "" {
			t.Fatal(kind, seen.Problem)
		}
	}
	// login is followed by the first look of the page. An account has no computer here before its first grant.
	login := func(email string) {
		t.Helper()
		act("login", map[string]any{"route": "cn", "email": email, "password": labPassword})
		act("refresh")
	}
	allow := func(project int) {
		t.Helper()
		act("authorize", map[string]any{"projectId": projects[project].ID, "name": "Native desk"})
	}
	opened := func(project int) {
		t.Helper()
		zcUntil(t, "the folder is open", func() bool { return d.do(t, "look", nil).Open[project] })
	}
	// finish lets half of so many tasks end in each chat.
	finish := func(project, count int) {
		t.Helper()
		d.do(t, "seed", map[string]any{"project": project, "count": count})
	}
	// shown waits until the window tells exactly this about the results of a project.
	shown := func(project int, want string) []zcIssue {
		t.Helper()
		var text string
		for end := time.Now().Add(20 * time.Second); time.Now().Before(end); time.Sleep(5 * time.Millisecond) {
			now := d.do(t, "look", nil).Deliveries[projects[project].ID]
			text = fmt.Sprint(now.Waiting)
			for _, issue := range now.Issues {
				text += fmt.Sprintf(" %s:%s:%s:%d", issue.ChatArea, issue.Cause, issue.Standing, issue.Count)
			}
			if text == want {
				return now.Issues
			}
		}
		t.Fatalf("expected %q, the window shows %q", want, text)
		return nil
	}
	// saved counts the results that the controller has from one account.
	saved := func(user string) (count int) {
		l.store.View(func(st State) {
			for _, r := range st.RunLedger {
				if r.User == user {
					count++
				}
			}
		})
		return
	}
	received := func(user string, count int) {
		t.Helper()
		if n := saved(user); n != count {
			t.Fatalf("the controller has %d results instead of %d", n, count)
		}
	}
	// end stops waiting for exactly what the window has listed.
	end := func(project int, issue zcIssue) {
		t.Helper()
		ids := make([]string, 0, len(issue.Records))
		for _, r := range issue.Records {
			if r.ID == "" || r.ExecutionID == "" || r.Status != "succeeded" || r.OccurredAt == 0 {
				t.Fatal("the user cannot recognize the result")
			}
			ids = append(ids, r.ID)
		}
		if len(ids) != issue.Count {
			t.Fatal("a result is missing from the list")
		}
		act("retire", map[string]any{"projectId": projects[project].ID, "chatArea": issue.ChatArea, "cause": issue.Cause, "records": ids})
		counts["ended"] += len(ids)
	}
	left := func(project int, unsaved, ended [2]int) {
		t.Helper()
		for area, now := range d.do(t, "tasks", nil).Tasks[project] {
			if now.Unsaved != unsaved[area] || now.Ended != ended[area] || now.Inputs != 0 {
				t.Fatal("unexpected results", project, area, now)
			}
		}
	}

	login(email)
	allow(0)
	allow(1)
	opened(0)
	opened(1)
	computer := zcLook(t, l.app).host.computer

	// Only the network is away. The window offers no end for anything, and everything goes out by itself.
	network.cut(true)
	d.until(t, "recovering")
	finish(0, 4)
	finish(1, 4)
	shown(0, "4")
	shown(1, "4")
	received(l.user, 0)
	network.cut(false)
	act("wake")
	for project := range projects {
		shown(project, "0")
		left(project, [2]int{}, [2]int{})
	}
	received(l.user, 8)
	counts["resumed"] = 8

	// Somebody else uses this computer and the same folder. The window tells only that there are results, no message of them
	// leaves, and the new account's own ones do.
	act("disconnect")
	finish(0, 4)
	act("logout")
	shown(0, "0 main:signedOut:needsReview:2 parallel:signedOut:needsReview:2")
	login(others)
	// The pause was the choice of the other account.
	allow(0)
	opened(0)
	finish(0, 2)
	zcUntil(t, "the new account's results arrive", func() bool { return saved(other) == 2 })
	for _, issue := range shown(0, "0 main:otherAccount:needsReview:2 parallel:otherAccount:needsReview:2") {
		for _, r := range issue.Records {
			if r.ID == "" || r.ExecutionID != "" || r.Status != "" || r.OccurredAt != 0 {
				t.Fatal("the window tells another account more than the number")
			}
			counts["hidden"]++
		}
	}
	left(0, [2]int{2, 2}, [2]int{})
	received(l.user, 8)
	// The account that they belong to comes back, and so does its pause.
	act("logout")
	login(email)
	d.until(t, "paused")
	received(l.user, 8)
	act("connect")
	shown(0, "0")
	received(l.user, 12)
	received(other, 2)
	counts["kept"] = 4

	// The extension on this computer takes one folder over in the meantime. What belongs to the other folder arrives.
	l.extension.enroll("", "")
	l.desktop = computer
	_, err := l.relate(computer, l.editor, true, nil)
	l.ok(err)
	away := func() {
		t.Helper()
		zcUntil(t, "the controller has noticed the end", func() bool { return zcLook(t, l.app).host == nil })
	}
	network.cut(true)
	away()
	finish(0, 2)
	finish(1, 4)
	l.extension.change("", "transfer", projects[1].Path, nil)
	taken := l.owner(l.extension.host, projects[1].Path, 2)
	network.cut(false)
	act("wake")
	issues := shown(1, "0 main:moved:undeliverable:2 parallel:moved:undeliverable:2")
	shown(0, "0")
	received(l.user, 14)
	// The user gives up on one chat. The rest waits, and it arrives after the folder has come back.
	end(1, issues[0])
	shown(1, "0 parallel:moved:undeliverable:2")
	left(1, [2]int{0, 2}, [2]int{2, 0})
	received(l.user, 14)
	folder := map[string]any{"projectId": projects[1].ID}
	act("inspect", folder, map[string]any{"name": "Native desk"})
	act("takeover", folder, map[string]any{"step": map[string]any{"kind": "switch"}})
	shown(1, "0")
	if back := l.active(); len(back) != 2 || taken.ComputerID != l.editor {
		t.Fatal("the folder did not come back", len(back))
	}
	left(1, [2]int{}, [2]int{2, 0})
	received(l.user, 16)
	counts["returned"] = 2

	// The account's computer gets new credentials elsewhere, so this one can never speak for it again.
	act("disconnect")
	away()
	finish(0, 4)
	l.extension.call("", "POST", "/computers/"+computer+"/recover", map[string]any{"confirmed": true})
	d.act(t, "connect")
	issues = shown(0, "0 main:identity:undeliverable:2 parallel:identity:undeliverable:2")
	for _, issue := range issues {
		end(0, issue)
	}
	shown(0, "0")
	left(0, [2]int{}, [2]int{2, 2})
	received(l.user, 16)
	received(other, 2)

	if took := d.quit(t); took > 2*time.Second {
		t.Fatal("the application waited for its end", took)
	}
	l.store.View(func(st State) {
		counts["saved"], counts["direct"] = len(st.RunLedger), len(st.Commands)
	})
	zcEvidence(t, "passed", counts)
}

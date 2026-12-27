// Read-only go test overlay for the optional ZoneCode HTTP integration.
package control

import (
	"context"
	"net/http"
	"net/http/httptest"
	"net/url"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
)

// TestZoneCodeOffice exercises the desktop HTTP client against the controller's in-memory repository.
// Only the port is passed to Rust. Both processes use disposable, non-production identities.
func TestZoneCodeOffice(t *testing.T) {
	app, server, _ := fixture(t)
	endpoint, err := url.Parse(server.URL)
	if err != nil || endpoint.Hostname() != "127.0.0.1" {
		t.Fatal("expected local IPv4 fixture")
	}
	hash, err := HashPassword("isolated-office-fixture")
	if err != nil {
		t.Fatal(err)
	}
	if err := app.store.Update(context.Background(), func(st *State) error {
		u := st.Users["u"]
		u.Email, u.EmailKey, u.Password = "lab@example.invalid", "lab@example.invalid", hash
		st.Users[u.ID] = u
		return nil
	}); err != nil {
		t.Fatal(err)
	}
	cmd := exec.CommandContext(t.Context(), os.Getenv("ZONECODE_OFFICE_TEST_BINARY"), "--exact", "--ignored", "remote::tests::isolated_workspace_controller")
	cmd.Env = append(os.Environ(), "ZONECODE_OFFICE_TEST_PORT="+endpoint.Port())
	if output, err := cmd.CombinedOutput(); err != nil || !strings.Contains(string(output), "test result: ok. 1 passed; 0 failed;") {
		t.Fatal("expected one successful native office test", err)
	}
	app.store.View(func(st State) {
		if len(st.Sessions) != 2 || len(st.Computers) != 3 || len(st.Workspaces) != 4 {
			t.Fatal("expected one additional computer, two area rows and no remaining login")
		}
		areas := map[string]Workspace{}
		for _, ws := range st.Workspaces {
			if ws.Path == "file:///fixture" {
				continue
			}
			if !ws.DirectoryBinding || !ws.Revoked || ws.SessionID != "" || ws.TargetVersion != 1 {
				t.Fatal("expected a revoked, context-free directory binding")
			}
			areas[ws.ChatArea] = ws
		}
		main, parallel := areas["main"], areas["parallel"]
		if main.ConversationID != "main" || parallel.ConversationID == "" || parallel.ConversationID == "main" ||
			main.Target == parallel.Target || main.Path != parallel.Path || main.ComputerID != parallel.ComputerID {
			t.Fatal("expected one directory with two independent area routes")
		}
		zcEvidence(t, "passed", map[string]int{"revoked": len(areas), "sessions": len(st.Sessions), "direct": len(st.Commands)})
		t.Log("one computer, one directory, distinct main and parallel routes; both revoked, no CLI session sent")
	})
}

// TestZoneCodeOwnership lets the native client meet two products that registered its folders earlier: an extension that
// is upgraded, and one that can no longer be started. The native side asks for each step of the other products, so both
// sides are checked against the same controller state. It uses the controller's own host lab.
func TestZoneCodeOwnership(t *testing.T) {
	l := newHostLab(newOwnershipLab(t, &memoryRepository{state: NewState()}))
	l.ok(l.store.Update(l.ctx, func(st *State) error {
		u := st.Users[l.user]
		u.Email, u.EmailKey = "lab@example.invalid", "lab@example.invalid"
		st.Users[u.ID] = u
		return nil
	}))
	root, err := filepath.EvalSymlinks(t.TempDir())
	l.ok(err)
	uri := func(name string) string { return (&url.URL{Scheme: "file", Path: filepath.Join(root, name)}).String() }
	for _, name := range []string{"shared #1", "abandoned"} {
		l.ok(os.Mkdir(filepath.Join(root, name), 0o700))
	}
	// The extension writes the same folder in another valid way. No name of a computer or product proves the relation.
	shared := strings.Replace(uri("shared #1"), "/shared", "/%73hared", 1) + "/"
	l.extension.ensure("", shared, true)
	l.studio.ensure("", uri("abandoned"), true)
	// A phone and the extension's own queue, which answers the controller whenever a directory may change hands.
	hand := &handLab{hostLab: l, queue: map[string][]map[string]any{}}
	online := func(code string) {
		t.Helper()
		hand.host, hand.viewer = l.extension.connect(), l.browse()
		hand.entries(shared)
		hand.host.run(func(route map[string]any) []map[string]any {
			hand.mu.Lock()
			defer hand.mu.Unlock()
			return hand.queue[route["workspacePath"].(string)]
		})
		if got := hand.host.status(l.extension, shared); got != code {
			t.Fatalf("extension: expected %q, got %q", code, got)
		}
	}
	online("")
	offline := func() {
		t.Helper()
		l.ok(hand.host.Close())
		l.eventually("the extension stayed online", func() bool { return l.row(l.extension, shared)["online"] == false })
	}
	reason := func() any { return l.row(l.extension, shared)["reason"] }
	registered := func(name string) string {
		t.Helper()
		for id, c := range l.store.state.Computers {
			if c.Name == name {
				return id
			}
		}
		t.Fatal("native client did not register its own computer")
		return ""
	}
	native := func() string { t.Helper(); return registered("Native desk") }
	// owned requires the shared folder's only active record, at exactly this revision.
	owned := func(computer string, revision int64) {
		t.Helper()
		identity, _ := legacyDirectory(uri("shared #1"))
		var owners []DirectoryOwner
		for _, owner := range l.active() {
			if owner.CandidateKey == identity.Candidate {
				owners = append(owners, owner)
			}
		}
		if len(owners) != 1 || owners[0].ComputerID != computer || owners[0].OwnerRevision != revision {
			t.Fatal("unexpected owner of the shared folder", owners)
		}
	}
	item, steps := "", 0
	step := map[string]func(){
		"suspended": func() {
			if reason() != "DIRECTORY_FROZEN" {
				t.Fatal("recovery did not suspend new work")
			}
		},
		"resumed": func() {
			if reason() == "DIRECTORY_FROZEN" || len(l.records().Owners) != 0 {
				t.Fatal("cancelling did not return the directory")
			}
		},
		"upgrade": func() {
			offline() // An update restarts the extension. Its next connection presents the new proof.
			l.extension.enroll("", "")
			online("")
		},
		"linked": func() {
			group, err := l.store.ResolveDeviceGroup(l.ctx, l.user, native())
			l.ok(err)
			for _, id := range group.Computers {
				if l.store.state.Computers[id].Version != 1 {
					t.Fatal("linking replaced a computer credential")
				}
			}
			if len(group.Computers) != 2 || l.row(l.extension, shared)["target"] != "vscode-main" {
				t.Fatal("linking moved the directory")
			}
		},
		"separate": func() {
			if l.row(l.extension, shared) == nil || l.row(&labProduct{computer: native()}, uri("shared #1")) == nil {
				t.Fatal("two machines cannot use the same path")
			}
			if code := hand.host.status(l.extension, shared); code != "" {
				t.Fatal("the other machine lost its registration", code)
			}
		},
		"busy": func() {
			item = hand.accept(shared)
			hand.entries(shared, labItem(item, "running"))
		},
		"finished": func() {
			hand.entries(shared)
			if saved := hand.end(shared, item, "succeeded"); saved["type"] != "queue.saved" {
				t.Fatal("a cancelled takeover stopped the extension", saved)
			}
			hand.works(shared)
		},
		"switched": func() {
			owned(native(), 3) // Granted once, released for the corrected answer, and now switched.
			if hand.host.wait("workspace.revoked")["workspacePath"] != shared || hand.host.status(l.extension, shared) != "STALE_TARGET" {
				t.Fatal("the extension still receives the folder")
			}
			l.extension.ensure("DIRECTORY_OWNED", shared, true)
		},
		"returned": func() {
			l.extension.change("", "transfer", shared, nil)
			owned(l.extension.computer, 4)
			if code := hand.host.status(l.extension, shared); code != "" {
				t.Fatal("the extension cannot receive again", code)
			}
			hand.works(shared)
		},
		"gone": func() {
			item = hand.accept(shared)
			offline()
		},
		"forced": func() {
			owned(native(), 5)
			// It comes back later. Its result is kept as history and reaches nobody.
			online("STALE_TARGET")
			if late := hand.end(shared, item, "succeeded"); late["type"] != "error" {
				t.Fatal("a late result was acknowledged", late)
			}
			row := l.row(&labProduct{computer: native()}, uri("shared #1"))
			if row["isRunning"] != false || row["online"] != false {
				t.Fatal("the late result reached the new owner", row)
			}
		},
		"taken": func() {
			l.studio.ensure("DIRECTORY_OWNED", uri("abandoned"), true)
			if owners := l.active(); len(owners) != 2 || owners[0].ComputerID != native() || owners[1].ComputerID != native() || l.row(l.studio, uri("abandoned")) != nil {
				t.Fatal("recovery did not leave one owner")
			}
		},
		"recovered": func() {
			l.extension.change("", "authorize", shared, nil) // Released by the native client, so it is free again.
			l.studio.call("", "POST", "/computers/"+native()+"/recover", map[string]any{"confirmed": true})
		},
		"again": func() {
			next := registered("Native desk 2")
			if l.store.state.Computers[native()].Version != 2 || l.row(&labProduct{computer: next}, uri("shared #1")) == nil || l.row(l.extension, shared) == nil {
				t.Fatal("registering again changed another product")
			}
		},
	}
	asked, answered := make(chan string), make(chan struct{})
	control := httptest.NewServer(http.HandlerFunc(func(_ http.ResponseWriter, r *http.Request) {
		asked <- strings.TrimPrefix(r.URL.Path, "/")
		select {
		case <-answered:
		case <-t.Context().Done():
		}
	}))
	t.Cleanup(control.Close)
	port := func(raw string) string {
		endpoint, err := url.Parse(raw)
		if err != nil || endpoint.Hostname() != "127.0.0.1" {
			t.Fatal("expected local IPv4 fixture")
		}
		return endpoint.Port()
	}
	cmd := exec.CommandContext(t.Context(), os.Getenv("ZONECODE_OFFICE_TEST_BINARY"), "--exact", "--ignored", "remote::tests::ownership::isolated_ownership_controller")
	cmd.Env = append(os.Environ(), "ZONECODE_OFFICE_TEST_PORT="+port(l.server.URL), "ZONECODE_OFFICE_TEST_STEPS="+port(control.URL), "ZONECODE_OFFICE_TEST_ROOT="+root)
	finished := make(chan string, 1)
	go func() {
		output, err := cmd.CombinedOutput()
		if err != nil {
			output = append(output, "\nfailed"...)
		}
		finished <- string(output)
	}()
	for output := ""; output == ""; {
		select {
		case name := <-asked:
			step[name]()
			steps++
			answered <- struct{}{}
		case output = <-finished:
			if !strings.Contains(output, "test result: ok. 1 passed; 0 failed;") || strings.HasSuffix(output, "failed") {
				t.Fatal("expected one successful native ownership test after step", steps)
			}
		}
	}
	own, accepted, live := l.records(), 0, 0
	for _, u := range own.Unresolved {
		if u.State == "accepted" {
			accepted++
		}
	}
	for _, w := range l.rows() {
		if !w.Revoked {
			live++
		}
	}
	zcEvidence(t, "passed", map[string]int{"steps": steps, "hosts": len(own.Hosts), "owners": len(own.Owners), "active": len(l.active()),
		"accepted": accepted, "live": live, "direct": len(l.store.state.Commands)})
}

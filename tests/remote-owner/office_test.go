// Read-only go test overlay for the optional ZoneCode HTTP integration.
package control

import (
	"context"
	"net/url"
	"os"
	"os/exec"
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
	if output, err := cmd.CombinedOutput(); err != nil {
		t.Fatalf("native client: %s", output)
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
		t.Log("one computer, one directory, distinct main and parallel routes; both revoked, no CLI session sent")
	})
}

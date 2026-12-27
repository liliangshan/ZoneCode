// Shared, test-only loopback fixture. Compiled through the temporary Go overlay.
package control

import (
	"bytes"
	"encoding/json"
	"fmt"
	"net"
	"net/http"
	"net/http/httptest"
	"net/url"
	"os"
	"os/exec"
	"regexp"
	"strings"
	"testing"
	"time"

	"github.com/gorilla/websocket"
)

// Only fixed scenario labels and measured counters leave this fixture. The runner
// binds the marker to the enclosing go test -json event, not an arbitrary log line.
func zcEvidence(t *testing.T, outcome string, counts map[string]int) {
	t.Helper()
	data, err := json.Marshal(counts)
	if err != nil {
		t.Fatal(err)
	}
	t.Logf("ZC_EVIDENCE %s %s", outcome, data)
}

// Check retransmission against the original event, not its position alone.
func zcCheckReplay(t *testing.T, lost, replay Frame) {
	t.Helper()
	if lost.Epoch == replay.Epoch || lost.RunID == "" || lost.RunID != replay.RunID ||
		lost.QueueID != replay.QueueID || lost.ItemID != replay.ItemID || lost.Status != replay.Status || lost.OccurredAt != replay.OccurredAt {
		t.Fatal("reconnect did not retry original event first")
	}
	lost.Epoch = replay.Epoch
	if queueRouteOf(lost) != queueRouteOf(replay) {
		t.Fatal("replay changed the original route")
	}
}

func zcRouteFor(dir, area, conversation string, version int64) Frame {
	return Frame{ComputerID: "a", WorkspacePath: dir, ChatArea: area, ConversationID: conversation,
		Target: "target-" + area, TargetVersion: version, RequestID: ID()}
}

func zcBind(t *testing.T, server *httptest.Server, r Frame) {
	t.Helper()
	status, result := chatRequest(t, server.URL, "POST", "/workspaces/ensure", map[string]any{
		"computerID": r.ComputerID, "workspacePath": r.WorkspacePath, "chatArea": r.ChatArea,
		"conversationId": r.ConversationID, "target": r.Target, "targetVersion": r.TargetVersion,
		"directoryBinding": true, "confirmed": r.ChatArea == "main",
	})
	if status != 200 || result["ok"] != true {
		t.Fatalf("bind %s: HTTP %d", r.ChatArea, status)
	}
}

func zcSend(t *testing.T, conn *websocket.Conn, value any) {
	t.Helper()
	if err := conn.SetWriteDeadline(time.Now().Add(4 * time.Second)); err != nil {
		t.Fatal(err)
	}
	if err := conn.WriteJSON(value); err != nil {
		t.Fatal(err)
	}
}

// Skip only directory notifications. An unexpected delivery fails the next assertion.
func zcRead(t *testing.T, conn *websocket.Conn) Frame {
	t.Helper()
	if err := conn.SetReadDeadline(time.Now().Add(4 * time.Second)); err != nil {
		t.Fatal(err)
	}
	for range 64 {
		var f Frame
		if err := conn.ReadJSON(&f); err != nil {
			t.Fatal(err)
		}
		if f.Type != "workspace.changed" {
			return f
		}
	}
	t.Fatal("notification limit")
	return Frame{}
}

// zcHostSocket opens the desktop's own connection with exactly the headers that its client wrote for it. The adapter only
// stands in for the transport: it adds nothing, so a proof or a capability that the client forgets is missing here too.
func zcHostSocket(t *testing.T, host string, instruction []byte) *websocket.Conn {
	t.Helper()
	var open struct{ Headers map[string]string }
	headers := http.Header{}
	if json.Unmarshal(instruction, &open) != nil {
		t.Fatal("invalid connection request")
	}
	for name, value := range open.Headers {
		headers.Set(name, value)
	}
	for _, name := range []string{"Authorization", "X-Computer-Id", "X-Computer-Version", "X-Computer-Credential", "X-Host-Id", "X-Host-Version", "X-Host-Credential", "X-Host-Capabilities", "X-Host-Process"} {
		if headers.Get(name) == "" {
			t.Fatal("the desktop did not present its application", name)
		}
	}
	return zcSocket(t, host, headers)
}

// zcMounted reads the greeting and requires the mounted protocol for the application that asked for it.
func zcMounted(t *testing.T, raw []byte, previous string) string {
	t.Helper()
	var hello struct {
		Type, Epoch, HostID, ResumeToken string
		HostBindingV1, MountV1           bool
		FrameBudget                      *frameBudget
	}
	if json.Unmarshal(raw, &hello) != nil || hello.Type != "hello" || hello.Epoch == "" || hello.Epoch == previous || hello.HostID == "" ||
		!hello.HostBindingV1 || !hello.MountV1 || hello.ResumeToken == "" || hello.FrameBudget == nil {
		t.Fatal("expected a new mounted connection")
	}
	return hello.Epoch
}

// zcMount passes one attach or detach on and returns the untouched answer. Only the client decides whether it is enough.
func zcMount(t *testing.T, conn *websocket.Conn, raw []byte) []byte {
	t.Helper()
	var request, answer hostFrame
	if json.Unmarshal(raw, &request) != nil || request.MountID == "" {
		t.Fatal("invalid mount request")
	}
	zcSend(t, conn, json.RawMessage(raw))
	if err := conn.SetReadDeadline(time.Now().Add(4 * time.Second)); err != nil {
		t.Fatal(err)
	}
	_, reply, err := conn.ReadMessage()
	if err != nil || json.Unmarshal(reply, &answer) != nil || answer.Type != request.Type+"ed" || answer.RequestID != request.RequestID || answer.mountProof != request.mountProof {
		t.Fatal("uncorrelated mount answer", answer.Type, answer.Code, err)
	}
	return reply
}

func zcSocket(t *testing.T, host string, headers http.Header) *websocket.Conn {
	t.Helper()
	if ip, _, err := net.SplitHostPort(host); err != nil || ip != "127.0.0.1" {
		t.Fatal("expected IPv4 loopback fixture")
	}
	conn, _, err := websocket.DefaultDialer.Dial("ws://"+host+"/workspace/ws", headers)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = conn.Close() })
	return conn
}

// The adapter only carries frames. Counts come from the controlled child's
// received.jsonl via the native assertions, not the number of queue replies.
type zcNative struct {
	cmd    *exec.Cmd
	output bytes.Buffer
}

func zcStartNative(t *testing.T, endpoint *url.URL, test string) (*net.TCPConn, *zcNative) {
	t.Helper()
	if endpoint.Hostname() != "127.0.0.1" || endpoint.Port() == "" {
		t.Fatal("expected loopback controller")
	}
	listener, err := net.ListenTCP("tcp4", &net.TCPAddr{IP: net.IPv4(127, 0, 0, 1)})
	if err != nil {
		t.Fatal(err)
	}
	defer listener.Close()
	if err = listener.SetDeadline(time.Now().Add(15 * time.Second)); err != nil {
		t.Fatal(err)
	}
	cmd := exec.CommandContext(t.Context(), os.Getenv("ZONECODE_OFFICE_TEST_BINARY"), "--exact", "--ignored", "--show-output", test)
	cmd.Env = append(os.Environ(), "ZONECODE_OFFICE_TEST_PORT="+endpoint.Port(), fmt.Sprintf("ZONECODE_FRAME_PORT=%d", listener.Addr().(*net.TCPAddr).Port))
	native := &zcNative{cmd: cmd}
	cmd.Stdout, cmd.Stderr = &native.output, &native.output
	if err = cmd.Start(); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		if cmd.ProcessState == nil {
			_ = cmd.Process.Kill()
			_ = cmd.Wait()
		}
	})
	pipe, err := listener.AcceptTCP()
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = pipe.Close() })
	if err = pipe.SetDeadline(time.Now().Add(40 * time.Second)); err != nil {
		t.Fatal(err)
	}
	return pipe, native
}

func (n *zcNative) inputs(t *testing.T) (int, int) {
	t.Helper()
	return n.projectInputs(t, 1)
}

// passed waits for the end of the process and requires that its own assertions held.
func (n *zcNative) passed(t *testing.T) {
	t.Helper()
	if err := n.cmd.Wait(); err != nil || !strings.Contains(n.output.String(), "test result: ok. 1 passed; 0 failed;") {
		// Allow only a source basename and line/column, never assertion data.
		at := regexp.MustCompile(`panicked at (?:[^\r\n]*/)?([a-zA-Z0-9_]+\.rs:\d+:\d+)`).FindStringSubmatch(n.output.String())
		if len(at) == 2 {
			// Only the FIFO helper's bounded counters may accompany the source location.
			counts := regexp.MustCompile(`(?m)^timed out: rows=([0-9]{1,6}), results=([0-9]{1,6}), paused=(true|false)$`).FindStringSubmatch(n.output.String())
			if len(counts) == 4 {
				t.Fatalf("native assertion failed at %s: rows=%s results=%s paused=%s", at[1], counts[1], counts[2], counts[3])
			}
			t.Fatalf("native assertion failed at %s", at[1])
		}
		t.Fatal("native assertions did not pass", err)
	}
}

func (n *zcNative) projectInputs(t *testing.T, projects int) (int, int) {
	t.Helper()
	n.passed(t)
	var main, parallel, matches int
	for _, line := range strings.Split(n.output.String(), "\n") {
		if strings.HasPrefix(line, "ZC_INPUTS ") {
			matches++
			var m, p int
			if _, err := fmt.Sscanf(line, "ZC_INPUTS %d %d", &m, &p); err != nil || m < 0 || p < 0 {
				t.Fatal("invalid controlled input counts")
			}
			main += m
			parallel += p
		}
	}
	if matches != projects {
		t.Fatal("missing or duplicate controlled input counts")
	}
	return main, parallel
}

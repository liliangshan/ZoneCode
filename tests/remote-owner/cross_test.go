// Test-only WebSocket adapter for the native ZoneCode queue. Nothing here writes controller source.
package control

import (
	"bufio"
	"bytes"
	"encoding/json"
	"fmt"
	"image"
	"image/color"
	"image/jpeg"
	"io"
	"net"
	"net/http"
	"net/url"
	"os"
	"os/exec"
	"strings"
	"testing"
	"time"

	"github.com/gorilla/websocket"
)

// zcRemote represents an authenticated test viewer, never an installed product or live account.
type zcRemote struct {
	conn *websocket.Conn
	csrf string
}

// zcExchange writes one message with a bounded deadline. Only validated fixture connections are used.
func zcExchange(t *testing.T, c *websocket.Conn, value any) {
	t.Helper()
	if err := c.SetWriteDeadline(time.Now().Add(4 * time.Second)); err != nil {
		t.Fatal(err)
	}
	if err := c.WriteJSON(value); err != nil {
		t.Fatal(err)
	}
}

// zcNext waits for one specific response, tolerating only the controller's viewer notifications.
// An error is surfaced immediately instead of waiting for a success after a rejected operation.
func zcNext(t *testing.T, c *websocket.Conn, expected string) json.RawMessage {
	t.Helper()
	if err := c.SetReadDeadline(time.Now().Add(4 * time.Second)); err != nil {
		t.Fatal(err)
	}
	for i := 0; i < 64; i++ {
		_, raw, err := c.ReadMessage()
		if err != nil {
			t.Fatalf("awaiting %s: %v", expected, err)
		}
		var header struct{ Type, Code string }
		if err = json.Unmarshal(raw, &header); err != nil {
			t.Fatal(err)
		}
		if header.Type == expected {
			return raw
		}
		if header.Type != "workspace.changed" && header.Type != "question.closed" && header.Type != "computer.changed" {
			t.Fatalf("awaiting %s: received %s (%s)", expected, header.Type, header.Code)
		}
	}
	t.Fatal("notification limit")
	return nil
}

// zcCrossSocket establishes a loopback transport and leaves hello consumption to its caller.
func zcCrossSocket(t *testing.T, host string, headers http.Header) *websocket.Conn {
	t.Helper()
	conn, _, err := websocket.DefaultDialer.Dial("ws://"+host+"/workspace/ws", headers)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = conn.Close() })
	return conn
}

// zcPhotoRequest creates a web fixture request against the ephemeral controller only.
func zcPhotoRequest(t *testing.T, origin, endpoint, mime string, body []byte) *http.Request {
	t.Helper()
	r, err := http.NewRequestWithContext(t.Context(), http.MethodPost, origin+prefix+"/computers/a/"+endpoint, bytes.NewReader(body))
	if err != nil {
		t.Fatal(err)
	}
	r.AddCookie(&http.Cookie{Name: cookieName, Value: "web-token"})
	r.Header.Set("Origin", origin)
	r.Header.Set("X-CSRF-Token", "csrf")
	r.Header.Set("Content-Type", mime)
	return r
}

// zcUpload stages three distinguishable JPEGs under the current area and returns only their refs.
func zcUpload(t *testing.T, client *http.Client, origin string, route Frame, epoch string) json.RawMessage {
	t.Helper()
	query := url.Values{"workspacePath": {route.WorkspacePath}, "chatArea": {route.ChatArea}, "conversationId": {route.ConversationID}, "target": {route.Target}, "targetVersion": {fmt.Sprint(route.TargetVersion)}, "queue": {"1"}, "epoch": {epoch}}
	var refs []string
	for _, shade := range []uint8{25, 105, 230} {
		var buffer bytes.Buffer
		pixels := image.NewGray(image.Rect(0, 0, 8, 6))
		for y := range 6 {
			for x := range 8 {
				pixels.SetGray(x, y, color.Gray{Y: shade})
			}
		}
		if err := jpeg.Encode(&buffer, pixels, nil); err != nil {
			t.Fatal(err)
		}
		req := zcPhotoRequest(t, origin, "input-images?"+query.Encode(), "image/jpeg", buffer.Bytes())
		res, err := client.Do(req)
		if err != nil {
			t.Fatal(err)
		}
		var saved struct {
			InputImage string `json:"inputImage"`
		}
		err = json.NewDecoder(res.Body).Decode(&saved)
		_ = res.Body.Close()
		if err != nil || res.StatusCode != 200 || !inputRefPattern.MatchString(saved.InputImage) {
			t.Fatalf("input image upload: %d", res.StatusCode)
		}
		refs = append(refs, saved.InputImage)
	}
	out, err := json.Marshal(refs)
	if err != nil {
		t.Fatal(err)
	}
	return out
}

// zcPreview waits in parallel with the native owner. Report only the JPEG digest or a denial.
func zcPreview(client *http.Client, req *http.Request, done chan<- json.RawMessage) {
	res, err := client.Do(req)
	if err != nil {
		done <- nil
		return
	}
	defer res.Body.Close()
	data, err := io.ReadAll(io.LimitReader(res.Body, inputImageLimit+1))
	if err != nil || len(data) > inputImageLimit {
		done <- nil
		return
	}
	if res.StatusCode == 404 && res.Header.Get("Content-Type") != "image/jpeg" {
		done <- json.RawMessage(`{"status":404}`)
		return
	}
	if res.StatusCode != 200 || res.Header.Get("Content-Type") != "image/jpeg" || res.Header.Get("Cache-Control") != "private, no-store" {
		done <- nil
		return
	}
	out, _ := json.Marshal(map[string]any{"status": 200, "digest": Digest(string(data))})
	done <- out
}

// TestZoneCodeCross uses the real controller relay, web cookie and miniapp session. The native test
// client is the only queue owner. No recorded prompt, cookie or credential is printed on failure.
func TestZoneCodeCross(t *testing.T) {
	app, server, token, csrf := miniFixture(t)
	photos := os.Getenv("ZONECODE_PHOTO_CHECK") == "1"
	if photos {
		app.config.ImageDir = t.TempDir()
	}
	u, err := url.Parse(server.URL)
	if err != nil || u.Hostname() != "127.0.0.1" {
		t.Fatal("expected IPv4 loopback")
	}
	listener, err := net.ListenTCP("tcp4", &net.TCPAddr{IP: net.IPv4(127, 0, 0, 1)})
	if err != nil {
		t.Fatal(err)
	}
	defer listener.Close()
	if err = listener.SetDeadline(time.Now().Add(15 * time.Second)); err != nil {
		t.Fatal(err)
	}
	cmd := exec.CommandContext(t.Context(), os.Getenv("ZONECODE_OFFICE_TEST_BINARY"), "--exact", "--ignored", "runtime::tests::fifo::cross::controller_matrix")
	cmd.Env = append(os.Environ(), "ZONECODE_OFFICE_TEST_PORT="+u.Port(), fmt.Sprintf("ZONECODE_FRAME_PORT=%d", listener.Addr().(*net.TCPAddr).Port))
	var output bytes.Buffer
	cmd.Stdout, cmd.Stderr = &output, &output
	if err = cmd.Start(); err != nil {
		t.Fatal(err)
	}
	defer func() {
		if cmd.ProcessState == nil {
			_ = cmd.Process.Kill()
			_ = cmd.Wait()
		}
		if t.Failed() {
			t.Logf("native assertions: %s", output.String())
		}
	}()
	pipe, err := listener.AcceptTCP()
	if err != nil {
		t.Fatal(err)
	}
	defer pipe.Close()
	if err = pipe.SetDeadline(time.Now().Add(40 * time.Second)); err != nil {
		t.Fatal(err)
	}
	web := dial(t, server, "")
	mini := zcCrossSocket(t, u.Host, http.Header{"Authorization": {"Bearer " + token}, "Referer": {testMiniReferer}})
	zcNext(t, mini, "hello")
	viewers := map[string]zcRemote{"web": {web, "csrf"}, "mini": {mini, csrf}}
	scanner := bufio.NewScanner(pipe)
	scanner.Buffer(make([]byte, 4096), 256*1024)
	var host *websocket.Conn
	var pending *websocket.Conn
	var request, relay, browser, epoch string
	var route Frame
	var replies, questions, previews int
	var preview chan json.RawMessage
	var expired, disconnected bool
	for scanner.Scan() {
		var input struct {
			Type, Viewer, QuestionID string
			Queue                    json.RawMessage
		}
		if err = json.Unmarshal(scanner.Bytes(), &input); err != nil {
			t.Fatal(err)
		}
		var response json.RawMessage
		switch input.Type {
		case "open":
			h := http.Header{}
			h.Set("Authorization", "Bearer extension-token")
			h.Set("X-Computer-ID", "a")
			h.Set("X-Computer-Credential", "computer-secret")
			h.Set("X-Computer-Version", "1")
			host = zcCrossSocket(t, u.Host, h)
			response = zcNext(t, host, "hello")
			var hello Frame
			if json.Unmarshal(response, &hello) != nil || hello.Epoch == "" {
				t.Fatal("missing epoch")
			}
			epoch = hello.Epoch
		case "workspace.status":
			if err = json.Unmarshal(scanner.Bytes(), &route); err != nil {
				t.Fatal(err)
			}
			zcExchange(t, host, json.RawMessage(scanner.Bytes()))
			response = zcNext(t, host, "queue.registered")
		case "upload":
			if !photos || pending != nil || expired {
				t.Fatal("unexpected upload")
			}
			response = zcUpload(t, server.Client(), server.URL, route, epoch)
		case "preview":
			if !photos || preview != nil || pending != nil {
				t.Fatal("overlapping preview")
			}
			var body map[string]any
			if err = json.Unmarshal(input.Queue, &body); err != nil {
				t.Fatal(err)
			}
			body["computerId"], body["workspacePath"], body["chatArea"], body["conversationId"] = route.ComputerID, route.WorkspacePath, route.ChatArea, route.ConversationID
			body["target"], body["targetVersion"], body["epoch"] = route.Target, route.TargetVersion, epoch
			data, e := json.Marshal(body)
			if e != nil {
				t.Fatal(e)
			}
			preview = make(chan json.RawMessage, 1)
			req := zcPhotoRequest(t, server.URL, "queue-preview", "application/json", data)
			go zcPreview(server.Client(), req, preview)
			response = zcNext(t, host, "queue.preview")
		case "previewResult":
			if preview == nil {
				t.Fatal("missing preview")
			}
			select {
			case response = <-preview:
				if response == nil {
					t.Fatal("invalid preview response")
				}
			case <-time.After(4 * time.Second):
				t.Fatal("preview timed out")
			}
			previews++
			preview = nil
		case "expire":
			if !photos || expired || pending != nil {
				t.Fatal("unexpected expiry")
			}
			root, e := app.inputRoot(false)
			if e != nil {
				t.Fatal(e)
			}
			day := inputDay(time.Now())
			if _, e = root.Stat(day); e != nil {
				t.Fatal("no staged photos")
			}
			if e = app.pruneInputImages(time.Now().AddDate(0, 0, 3)); e != nil {
				t.Fatal(e)
			}
			if _, e = root.Stat(day); !os.IsNotExist(e) {
				t.Fatal("photos not expired")
			}
			_ = root.Close()
			expired = true
			response = []byte(`{"expired":true}`)
		case "leave":
			if !photos || pending != nil || disconnected || preview != nil {
				t.Fatal("unexpected detach")
			}
			// Both viewers began an edit. Wait for both detach messages before allowing Resume.
			_ = web.Close()
			_ = mini.Close()
			response = zcNext(t, host, "queue.detach")
			disconnected = true
		case "nextDetach":
			if !disconnected {
				t.Fatal("missing viewer disconnect")
			}
			response = zcNext(t, host, "queue.detach")
		case "call", "ask", "denied":
			viewer, ok := viewers[input.Viewer]
			if !ok || pending != nil || route.ChatArea != "main" {
				t.Fatal("unbound or overlapping request")
			}
			request = ID()
			frame := Frame{Type: "queue.request", CSRF: viewer.csrf, RequestID: request, ComputerID: route.ComputerID, WorkspacePath: route.WorkspacePath,
				ChatArea: route.ChatArea, ConversationID: route.ConversationID, Target: route.Target, TargetVersion: route.TargetVersion, Epoch: epoch, Queue: input.Queue}
			if input.Type == "ask" {
				frame.Type, frame.QuestionID, frame.Selections = "question.answer", input.QuestionID, []QuestionChoice{{Selected: []int{0}}}
			} else if input.Type == "denied" {
				frame.CSRF = "invalid-fixture-csrf"
			}
			zcExchange(t, viewer.conn, frame)
			if input.Type == "denied" {
				response = zcNext(t, viewer.conn, "error")
				break
			}
			response = zcNext(t, host, frame.Type)
			var forwarded Frame
			if json.Unmarshal(response, &forwarded) != nil || forwarded.RequestID != request || forwarded.BrowserID == "" || queueRouteOf(forwarded) != queueRouteOf(frame) {
				t.Fatal("forwarded identity mismatch")
			}
			pending, relay, browser = viewer.conn, forwarded.RelayID, forwarded.BrowserID
		case "queue.reply", "question.answered":
			var result Frame
			if pending == nil || json.Unmarshal(scanner.Bytes(), &result) != nil || result.RequestID != request || result.BrowserID != browser || result.RelayID != relay || result.Epoch != epoch {
				t.Fatal("uncorrelated owner reply")
			}
			zcExchange(t, host, json.RawMessage(scanner.Bytes()))
			kind := "queue.result"
			if input.Type == "question.answered" {
				kind = input.Type
				questions++
			} else {
				replies++
			}
			response = zcNext(t, pending, kind)
			var delivered Frame
			if json.Unmarshal(response, &delivered) != nil || delivered.RequestID != request || delivered.Code != result.Code {
				t.Fatal("viewer received a different adjudication")
			}
			pending = nil
		case "close":
			_ = host.Close()
			response = []byte(`{"closed":true}`)
		default:
			t.Fatal("unsupported transport instruction or direct send")
		}
		if _, err = fmt.Fprintf(pipe, "%s\n", response); err != nil {
			t.Fatal(err)
		}
	}
	if err = scanner.Err(); err != nil {
		t.Fatal(err)
	}
	if err = cmd.Wait(); err != nil || !strings.Contains(output.String(), "1 passed") || pending != nil {
		t.Fatal("native matrix did not finish", err)
	}
	if photos {
		if !expired || !disconnected || preview != nil || previews < 5 || replies < 16 || questions != 0 {
			t.Fatal("image handoff checks incomplete")
		}
	} else if questions != 1 || replies < 30 {
		t.Fatal("cross-client checks incomplete")
	}
	app.store.View(func(st State) {
		if len(st.Commands) != 0 {
			t.Fatal("unexpected direct command")
		}
	})
	if photos {
		t.Logf("photo relay: both viewers closed; expired staging; CLI [B,C]+caption, [A,B] only; preview checks=%d, queue replies=%d, direct commands=0", previews, replies)
	} else {
		t.Logf("native/web/mini protocol: 9 submit-edit pairs; queue replies=%d, answers=%d, direct commands=0", replies, questions)
	}
}

package main

import (
	"context"
	"encoding/json"
	"fmt"
	acp "github.com/coder/acp-go-sdk"
	"io"
	"os"
	"os/exec"
	"strconv"
	"sync"
	"syscall"
	"time"
)

type sample struct {
	start         time.Time
	first         float64
	events, bytes int
	done          chan struct{}
	mu            sync.Mutex
}
type record struct {
	Session int     `json:"session"`
	Round   int     `json:"round"`
	Elapsed float64 `json:"elapsed_ms"`
	First   float64 `json:"first_text_ms"`
	Events  int     `json:"events"`
	Bytes   int     `json:"bytes"`
	Passed  bool    `json:"passed"`
}
type client struct {
	mu      sync.Mutex
	samples map[acp.SessionId]*sample
	chunks  int
}

func (c *client) SessionUpdate(_ context.Context, n acp.SessionNotification) error {
	if n.Update.AgentMessageChunk == nil || n.Update.AgentMessageChunk.Content.Text == nil {
		return nil
	}
	text := n.Update.AgentMessageChunk.Content.Text.Text
	if text == "" {
		return nil
	}
	c.mu.Lock()
	s := c.samples[n.SessionId]
	c.mu.Unlock()
	if s == nil {
		return fmt.Errorf("unrouted notification")
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.events == 0 {
		s.first = float64(time.Since(s.start).Nanoseconds()) / 1e6
	}
	s.events++
	s.bytes += len(text)
	if s.events == c.chunks {
		close(s.done)
	}
	if s.events > c.chunks {
		return fmt.Errorf("extra text event")
	}
	return nil
}
func (c *client) RequestPermission(context.Context, acp.RequestPermissionRequest) (acp.RequestPermissionResponse, error) {
	return acp.RequestPermissionResponse{Outcome: acp.RequestPermissionOutcome{Cancelled: &acp.RequestPermissionOutcomeCancelled{}}}, nil
}
func (c *client) ReadTextFile(context.Context, acp.ReadTextFileRequest) (acp.ReadTextFileResponse, error) {
	return acp.ReadTextFileResponse{}, fmt.Errorf("unsupported")
}
func (c *client) WriteTextFile(context.Context, acp.WriteTextFileRequest) (acp.WriteTextFileResponse, error) {
	return acp.WriteTextFileResponse{}, fmt.Errorf("unsupported")
}
func (c *client) CreateTerminal(context.Context, acp.CreateTerminalRequest) (acp.CreateTerminalResponse, error) {
	return acp.CreateTerminalResponse{}, fmt.Errorf("unsupported")
}
func (c *client) KillTerminal(context.Context, acp.KillTerminalRequest) (acp.KillTerminalResponse, error) {
	return acp.KillTerminalResponse{}, fmt.Errorf("unsupported")
}
func (c *client) TerminalOutput(context.Context, acp.TerminalOutputRequest) (acp.TerminalOutputResponse, error) {
	return acp.TerminalOutputResponse{}, fmt.Errorf("unsupported")
}
func (c *client) ReleaseTerminal(context.Context, acp.ReleaseTerminalRequest) (acp.ReleaseTerminalResponse, error) {
	return acp.ReleaseTerminalResponse{}, fmt.Errorf("unsupported")
}
func (c *client) WaitForTerminalExit(context.Context, acp.WaitForTerminalExitRequest) (acp.WaitForTerminalExitResponse, error) {
	return acp.WaitForTerminalExitResponse{}, fmt.Errorf("unsupported")
}

func resource() (float64, float64) {
	var r syscall.Rusage
	must(syscall.Getrusage(syscall.RUSAGE_SELF, &r))
	return float64(r.Utime.Sec+r.Stime.Sec)*1000 + float64(r.Utime.Usec+r.Stime.Usec)/1000, float64(r.Maxrss) / 1048576
}
func must(err error) {
	if err != nil {
		panic(err)
	}
}
func integer(s string) int { v, e := strconv.Atoi(s); must(e); return v }
func main() {
	rounds, chunks, count := integer(os.Args[1]), integer(os.Args[2]), integer(os.Args[3])
	executable := os.Args[4]
	ctx, cancel := context.WithTimeout(context.Background(), 90*time.Second)
	defer cancel()
	init := time.Now()
	c := &client{samples: make(map[acp.SessionId]*sample), chunks: chunks}
	cmd := exec.CommandContext(ctx, executable)
	cmd.Stderr = io.Discard
	input, err := cmd.StdinPipe()
	must(err)
	output, err := cmd.StdoutPipe()
	must(err)
	must(cmd.Start())
	defer func() { input.Close(); must(cmd.Wait()) }()
	conn := acp.NewClientSideConnection(c, input, output)
	_, err = conn.Initialize(ctx, acp.InitializeRequest{ProtocolVersion: 1})
	must(err)
	sessions := make([]acp.SessionId, 0, count)
	for i := 0; i < count; i++ {
		s, e := conn.NewSession(ctx, acp.NewSessionRequest{Cwd: os.Getenv("BENCH_CWD"), McpServers: []acp.McpServer{}})
		must(e)
		sessions = append(sessions, s.SessionId)
	}
	initialization := float64(time.Since(init).Nanoseconds()) / 1e6
	started := time.Now()
	cpu, _ := resource()
	var wg sync.WaitGroup
	rows := make(chan []record, count)
	for index, id := range sessions {
		wg.Add(1)
		go func(index int, id acp.SessionId) {
			defer wg.Done()
			batch := make([]record, 0, rounds)
			for round := 0; round < rounds; round++ {
				s := &sample{start: time.Now(), done: make(chan struct{})}
				c.mu.Lock()
				c.samples[id] = s
				c.mu.Unlock()
				response, e := conn.Prompt(ctx, acp.PromptRequest{SessionId: id, Prompt: []acp.ContentBlock{acp.TextBlock(strconv.Itoa(chunks))}})
				must(e)
				if string(response.StopReason) != "end_turn" {
					panic("unexpected stop reason")
				}
				select {
				case <-s.done:
				case <-ctx.Done():
					panic("missing events")
				}
				s.mu.Lock()
				if s.events != chunks || s.bytes != chunks*64 {
					panic("event/byte mismatch")
				}
				batch = append(batch, record{index, round, float64(time.Since(s.start).Nanoseconds()) / 1e6, s.first, s.events, s.bytes, true})
				s.mu.Unlock()
			}
			rows <- batch
		}(index, id)
	}
	wg.Wait()
	wall := float64(time.Since(started).Nanoseconds()) / 1e6
	endCPU, rss := resource()
	close(rows)
	all := make([]record, 0, rounds*count)
	for batch := range rows {
		all = append(all, batch...)
	}
	report := map[string]any{"client": "go-coder", "rounds": rounds, "chunks": chunks, "sessions": count, "initialization_ms": initialization, "import_ms": 0, "prompt_wall_ms": wall, "prompt_cpu_ms": endCPU - cpu, "peak_client_rss_mib": rss, "events": rounds * count * chunks, "bytes": rounds * count * chunks * 64, "turns": all}
	data, err := json.Marshal(report)
	must(err)
	fmt.Println(string(data))
}

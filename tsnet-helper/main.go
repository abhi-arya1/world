// world-tsnet: tiny bundled Tailscale tsnet reverse-proxy for World.
// Joins your tailnet as its own dedicated device (world-<device>.<tailnet>.ts.net),
// terminates automatic Tailscale HTTPS on :443 AND direct HTTP on :47831,
// verifies caller identity via WhoIs, injects Tailscale-User-Login headers,
// and forwards requests to World's local serve Unix socket.
//
// Zero system tailscaled required — works identically on macOS and Linux.
package main

import (
	"context"
	"crypto/tls"
	"encoding/json"
	"flag"
	"fmt"
	"log"
	"net"
	"net/http"
	"net/http/httputil"
	"os"
	"os/signal"
	"path/filepath"
	"strings"
	"sync"
	"syscall"
	"time"

	"tailscale.com/ipn"
	"tailscale.com/tsnet"
)

type StatusSnapshot struct {
	State      string   `json:"state"`
	Hostname   string   `json:"hostname"`
	DNSName    string   `json:"dns_name,omitempty"`
	IP         string   `json:"ip,omitempty"`
	HTTPSURL   string   `json:"https_url,omitempty"`
	HTTPURL    string   `json:"http_url,omitempty"`
	AuthURL    string   `json:"auth_url,omitempty"`
	OwnerLogin string   `json:"owner_login,omitempty"`
	OwnerName  string   `json:"owner_name,omitempty"`
	OwnerID    int64    `json:"owner_id,omitempty"`
	Error      string   `json:"error,omitempty"`
	UpdatedAt  int64    `json:"updated_at"`
}

func writeStatusAtomic(path string, snap StatusSnapshot) {
	if path == "" {
		return
	}
	snap.UpdatedAt = time.Now().Unix()
	data, err := json.MarshalIndent(snap, "", "  ")
	if err != nil {
		return
	}
	_ = os.MkdirAll(filepath.Dir(path), 0700)
	tmp := path + ".tmp"
	if err := os.WriteFile(tmp, data, 0600); err == nil {
		_ = os.Rename(tmp, path)
	}
}

func main() {
	hostname := flag.String("hostname", "world", "tailnet hostname (e.g. world-mbp)")
	stateDir := flag.String("state-dir", "", "persistent tsnet state directory")
	upstreamSock := flag.String("upstream-sock", "", "World serve.sock unix socket path")
	statusFile := flag.String("status-file", "", "JSON status file updated as tsnet transitions")
	httpPort := flag.Int("http-port", 47831, "tailnet HTTP port for fast CLI/agent access (0 to disable)")
	httpsPort := flag.Int("https-port", 443, "tailnet HTTPS port for browsers/World.app (0 to disable)")
	authKey := flag.String("auth-key", "", "optional Tailscale auth key (or TS_AUTHKEY env)")
	allowMembers := flag.Bool("allow-members", false, "allow non-owner tailnet members")
	logout := flag.Bool("logout", false, "log out node and clear state dir")
	flag.Parse()

	if *stateDir == "" {
		home, _ := os.UserHomeDir()
		*stateDir = filepath.Join(home, ".local", "state", "world", "tsnet-node")
	}
	_ = os.MkdirAll(*stateDir, 0700)

	if *logout {
		_ = os.RemoveAll(*stateDir)
		fmt.Println("logged out")
		return
	}

	if *upstreamSock == "" {
		log.Fatal("missing --upstream-sock")
	}

	ak := strings.TrimSpace(*authKey)
	if ak == "" {
		ak = strings.TrimSpace(os.Getenv("TS_AUTHKEY"))
	}

	srv := &tsnet.Server{
		Hostname: *hostname,
		Dir:      *stateDir,
		AuthKey:  ak,
		Logf:     func(format string, args ...any) {}, // quiet by default; status goes to status-file
	}
	defer srv.Close()

	var mu sync.Mutex
	snap := StatusSnapshot{
		State:    "starting",
		Hostname: *hostname,
	}
	publish := func() {
		mu.Lock()
		cp := snap
		mu.Unlock()
		writeStatusAtomic(*statusFile, cp)
	}
	publish()

	if err := srv.Start(); err != nil {
		mu.Lock()
		snap.State = "error"
		snap.Error = err.Error()
		mu.Unlock()
		publish()
		log.Fatalf("tsnet start failed: %v", err)
	}

	lc, err := srv.LocalClient()
	if err != nil {
		log.Fatalf("local client failed: %v", err)
	}

	ctx, cancel := signal.NotifyContext(context.Background(), syscall.SIGINT, syscall.SIGTERM)
	defer cancel()

	// Watch IPN bus so auth_url appears within ~500ms and Running state updates instantly upon approval!
	readyCh := make(chan struct{})
	var readyOnce sync.Once

	go func() {
		watcher, err := lc.WatchIPNBus(ctx, ipn.NotifyInitialState)
		if err != nil {
			log.Printf("watch ipn bus error: %v", err)
			return
		}
		defer watcher.Close()
		for {
			n, err := watcher.Next()
			if err != nil {
				return
			}
			changed := false
			mu.Lock()
			if n.BrowseToURL != nil && *n.BrowseToURL != "" {
				snap.State = "needs-login"
				snap.AuthURL = *n.BrowseToURL
				changed = true
			}
			if n.State != nil {
				switch *n.State {
				case ipn.NeedsLogin:
					snap.State = "needs-login"
					changed = true
				case ipn.Starting:
					if snap.State != "needs-login" {
						snap.State = "starting"
						changed = true
					}
				case ipn.Running:
					snap.State = "running"
					snap.AuthURL = ""
					changed = true
					readyOnce.Do(func() { close(readyCh) })
				}
			}
			mu.Unlock()
			if changed {
				publish()
			}
		}
	}()

	// Wait until node is Running (or exit on signal)
	select {
	case <-ctx.Done():
		return
	case <-readyCh:
	}

	// Query self identity & DNS name
	st, err := lc.Status(ctx)
	if err != nil {
		log.Fatalf("tsnet status failed: %v", err)
	}

	dnsName := strings.TrimSuffix(st.Self.DNSName, ".")
	ipStr := ""
	for _, a := range st.Self.TailscaleIPs {
		if a.Is4() {
			ipStr = a.String()
			break
		}
	}
	if ipStr == "" && len(st.Self.TailscaleIPs) > 0 {
		ipStr = st.Self.TailscaleIPs[0].String()
	}

	ownerID := int64(st.Self.UserID)
	ownerLogin := ""
	ownerName := ""
	if u, ok := st.User[st.Self.UserID]; ok {
		ownerLogin = u.LoginName
		ownerName = u.DisplayName
	}

	httpsURL := ""
	if *httpsPort > 0 && dnsName != "" {
		if *httpsPort == 443 {
			httpsURL = "https://" + dnsName
		} else {
			httpsURL = fmt.Sprintf("https://%s:%d", dnsName, *httpsPort)
		}
	}
	httpURL := ""
	if *httpPort > 0 && dnsName != "" {
		httpURL = fmt.Sprintf("http://%s:%d", dnsName, *httpPort)
	}

	mu.Lock()
	snap.State = "running"
	snap.DNSName = dnsName
	snap.IP = ipStr
	snap.HTTPSURL = httpsURL
	snap.HTTPURL = httpURL
	snap.AuthURL = ""
	snap.OwnerID = ownerID
	snap.OwnerLogin = ownerLogin
	snap.OwnerName = ownerName
	mu.Unlock()
	publish()

	// Reverse proxy to World's local serve.sock with automatic WhoIs identity verification
	upstreamTransport := &http.Transport{
		DialContext: func(ctx context.Context, _, _ string) (net.Conn, error) {
			var d net.Dialer
			return d.DialContext(ctx, "unix", *upstreamSock)
		},
	}

	proxy := &httputil.ReverseProxy{
		Transport:     upstreamTransport,
		FlushInterval: -1, // flush NDJSON /exec/stream and binary /fs/raw immediately
		Director: func(req *http.Request) {
			req.URL.Scheme = "http"
			req.URL.Host = "world.local"
		},
		ErrorHandler: func(w http.ResponseWriter, r *http.Request, err error) {
			http.Error(w, "world upstream unavailable: "+err.Error(), http.StatusBadGateway)
		},
	}

	handler := http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		who, err := lc.WhoIs(r.Context(), r.RemoteAddr)
		if err != nil {
			http.Error(w, "tailnet identity check failed", http.StatusForbidden)
			return
		}
		if who.Node == nil || who.UserProfile == nil {
			http.Error(w, "unidentified tailnet caller", http.StatusForbidden)
			return
		}
		callerUID := int64(who.UserProfile.ID)
		if !*allowMembers && ownerID != 0 && callerUID != ownerID {
			http.Error(w, "tailnet caller is not the node owner", http.StatusForbidden)
			return
		}
		// Strip spoofed headers and inject verified Tailscale identity headers
		r.Header.Del("Tailscale-User-Login")
		r.Header.Del("Tailscale-User-Name")
		r.Header.Del("Tailscale-Node-Name")
		r.Header.Set("Tailscale-User-Login", who.UserProfile.LoginName)
		r.Header.Set("Tailscale-User-Name", who.UserProfile.DisplayName)
		r.Header.Set("Tailscale-Node-Name", strings.TrimSuffix(who.Node.Name, "."))
		r.Header.Set("X-Forwarded-Host", r.Host)
		proxy.ServeHTTP(w, r)
	})

	var wg sync.WaitGroup

	// 1. HTTPS listener on :443 using automatic Tailscale MagicDNS TLS certs
	if *httpsPort > 0 {
		ln, err := srv.Listen("tcp", fmt.Sprintf(":%d", *httpsPort))
		if err != nil {
			log.Printf("listen https :%d failed: %v", *httpsPort, err)
		} else {
			tlsLn := tls.NewListener(ln, &tls.Config{
				GetCertificate: lc.GetCertificate,
			})
			httpSrv := &http.Server{Handler: handler}
			wg.Add(1)
			go func() {
				defer wg.Done()
				<-ctx.Done()
				_ = httpSrv.Close()
			}()
			go func() {
				if err := httpSrv.Serve(tlsLn); err != nil && err != http.ErrServerClosed {
					log.Printf("https serve error: %v", err)
				}
			}()
		}
	}

	// 2. Direct HTTP listener on :47831 (for zero-overhead CLI/agent access over WireGuard)
	if *httpPort > 0 {
		ln, err := srv.Listen("tcp", fmt.Sprintf(":%d", *httpPort))
		if err != nil {
			log.Printf("listen http :%d failed: %v", *httpPort, err)
		} else {
			httpSrv := &http.Server{Handler: handler}
			wg.Add(1)
			go func() {
				defer wg.Done()
				<-ctx.Done()
				_ = httpSrv.Close()
			}()
			go func() {
				if err := httpSrv.Serve(ln); err != nil && err != http.ErrServerClosed {
					log.Printf("http serve error: %v", err)
				}
			}()
		}
	}

	<-ctx.Done()
	wg.Wait()
}

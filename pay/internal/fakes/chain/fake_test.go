package chain

import (
	"bytes"
	"encoding/json"
	"io"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
	"time"

	"doxland/pay/internal/registry"
)

const token = "0000000000000000000000000000000000000000000000000000000000000001"

func setup(t *testing.T) (*Fake, *httptest.Server, *httptest.Server) {
	reg, _ := registry.New("")
	f := New(reg, time.Now)
	data := httptest.NewServer(f.DataHandler())
	control := httptest.NewServer(f.ControlHandler(token))
	t.Cleanup(data.Close)
	t.Cleanup(control.Close)
	return f, data, control
}

func call(t *testing.T, method, url, auth, body string) (int, map[string]any, http.Header) {
	t.Helper()
	req, _ := http.NewRequest(method, url, bytes.NewReader([]byte(body)))
	if auth != "" {
		req.Header.Set("Authorization", "Bearer "+auth)
	}
	resp, err := http.DefaultClient.Do(req)
	if err != nil {
		return 0, nil, nil
	}
	defer resp.Body.Close()
	data, _ := io.ReadAll(resp.Body)
	out := map[string]any{}
	_ = json.Unmarshal(data, &out)
	return resp.StatusCode, out, resp.Header
}

func TestControlNeedsToken(t *testing.T) {
	_, _, control := setup(t)
	for _, auth := range []string{"", "wrong", strings.Repeat("0", 64)} {
		if st, _, _ := call(t, "GET", control.URL+"/calls", auth, ""); st != 404 {
			t.Fatalf("control without the token: %d", st)
		}
	}
	if st, _, _ := call(t, "GET", control.URL+"/calls", token, ""); st != 200 {
		t.Fatal("control with the token")
	}
}

func TestTransfersAndFaults(t *testing.T) {
	_, data, control := setup(t)
	st, out, _ := call(t, "POST", control.URL+"/tron/transfers", token,
		`{"to":"TR7NHqjeKQxGTCi8q8ZY4pL8otSzgjLj6t","asset":"TRX","amount":"5","from":null,"memo":null,"reference":null,"internal":false,"mempool":false}`)
	if st != 200 || out["position"] != "tx:0" || out["height"] != float64(3) {
		t.Fatalf("transfer %d %v", st, out)
	}
	rpc := func(network string) (int, map[string]any, http.Header) {
		return call(t, "POST", data.URL+"/"+network+"/a", "", `{"jsonrpc":"2.0","id":7,"method":"eth_chainId","params":[]}`)
	}
	for network, id := range map[string]string{"ethereum": "0x1", "bsc": "0x38", "polygon": "0x89", "arbitrum": "0xa4b1", "base": "0x2105"} {
		if _, out, _ := rpc(network); out["result"] != id || out["id"] != float64(7) {
			t.Fatalf("%s chain id %v", network, out)
		}
	}
	call(t, "POST", control.URL+"/ethereum/endpoints/a", token, `{"mode":"rate_limit","retry_after":9}`)
	if st, _, h := rpc("ethereum"); st != 429 || h.Get("Retry-After") != "9" {
		t.Fatalf("rate limit %d", st)
	}
	call(t, "POST", control.URL+"/ethereum/endpoints/a", token, `{"mode":"error"}`)
	if st, _, _ := rpc("ethereum"); st != 500 {
		t.Fatal("error mode")
	}
	call(t, "POST", control.URL+"/ethereum/endpoints/a", token, `{"mode":"down"}`)
	if st, _, _ := rpc("ethereum"); st != 0 {
		t.Fatal("down mode must break the connection")
	}
	if st, _, _ := call(t, "POST", control.URL+"/ethereum/endpoints/a", token, `{"mode":"bogus"}`); st != 400 {
		t.Fatal("unknown mode accepted")
	}
	if st, _, _ := call(t, "POST", control.URL+"/tron/transfers", token, `{"to":"x","asset":"BTC","amount":"1"}`); st != 400 {
		t.Fatal("asset outside the network accepted")
	}
	st, out, _ = call(t, "GET", control.URL+"/tron/state", token, "")
	if st != 200 || out["head"] != float64(3) {
		t.Fatalf("state %v", out)
	}
}

func TestTransactionIDsNeverRepeat(t *testing.T) {
	reg, _ := registry.New("")
	payees := []struct{ network, asset, to string }{
		{"polygon", "USDT", "0x5aAeb6053F3E94C9b9A09f33669435E7Ef1BeAed"},
		{"tron", "TRX", "TR7NHqjeKQxGTCi8q8ZY4pL8otSzgjLj6t"},
		{"solana", "SOL", "4vbetfAnRR1TVPw2T1ZepsmMtv758BGzHoxrGoKTjgK7"},
		{"ton", "TON", "0:" + strings.Repeat("ab", 32)},
		{"bitcoin", "BTC", "bc1qcr8te4kr609gcawutmrza0j4xv80jy8z306fyu"},
	}
	send := func(f *Fake, i int) string {
		p := payees[i]
		tr, err := f.AddTransfer(p.network, TransferRequest{To: p.to, Asset: p.asset, Amount: "10000001"})
		if err != nil {
			t.Fatalf("%s: %v", p.network, err)
		}
		return tr.TxID
	}
	first := New(reg, time.Now)
	before := send(first, 0)
	first.Reset()
	if send(first, 0) == before {
		t.Fatal("a reset reused a transaction id")
	}
	restarted := New(reg, time.Now)
	restarted.StartSequenceAfter(1 << 40)
	for i, p := range payees {
		if send(New(reg, time.Now), i) == send(restarted, i) {
			t.Fatalf("%s: a restarted fake reused a transaction id", p.network)
		}
	}
}

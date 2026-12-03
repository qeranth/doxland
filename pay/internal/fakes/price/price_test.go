package price

import (
	"io"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
	"time"
)

func TestControlAndModes(t *testing.T) {
	f := New(time.Now)
	data := httptest.NewServer(f.DataHandler())
	control := httptest.NewServer(f.ControlHandler(strings.Repeat("a", 64)))
	defer data.Close()
	defer control.Close()
	post := func(auth, body string) int {
		req, _ := http.NewRequest("POST", control.URL+"/prices", strings.NewReader(body))
		req.Header.Set("Authorization", "Bearer "+auth)
		resp, err := http.DefaultClient.Do(req)
		if err != nil {
			t.Fatal(err)
		}
		resp.Body.Close()
		return resp.StatusCode
	}
	if post("b", `{"source":"kraken","asset":"BTC","price":"1","mode":"ok"}`) != 404 {
		t.Fatal("control without the token")
	}
	if post(strings.Repeat("a", 64), `{"source":"kraken","asset":"BTC","price":"-1","mode":"ok"}`) != 400 {
		t.Fatal("negative price accepted")
	}
	if post(strings.Repeat("a", 64), `{"source":"binance","asset":"BTC","price":"70000.5","mode":"rate_limit"}`) != 200 {
		t.Fatal("set")
	}
	resp, err := http.Get(data.URL + "/binance/api/v3/ticker/price?symbol=BTCUSDT")
	if err != nil {
		t.Fatal(err)
	}
	resp.Body.Close()
	if resp.StatusCode != 429 || resp.Header.Get("Retry-After") == "" {
		t.Fatalf("rate limit %d", resp.StatusCode)
	}
	resp, _ = http.Get(data.URL + "/coinbase/v2/prices/ETH-USD/spot")
	body, _ := io.ReadAll(resp.Body)
	resp.Body.Close()
	if !strings.Contains(string(body), `"amount":"3012.5"`) || !strings.Contains(string(body), `"base":"ETH"`) {
		t.Fatalf("coinbase shape %s", body)
	}
}

package gateway

import (
	"bytes"
	"io"
	"net/http"
	"strconv"
	"strings"
	"testing"
)

const hookSecret = "Xq7_secret-token_of_the_webhook_0123456789"

func telegramUpstream(s *seen) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		s.record(r)
		w.Header().Set("Set-Cookie", "tg=1")
		w.Header().Set("X-Doxland-Internal", "leak")
		w.WriteHeader(http.StatusOK)
	}
}

func hookHeaders() map[string]string {
	return map[string]string{
		"Content-Type":                    "application/json",
		"X-Telegram-Bot-Api-Secret-Token": hookSecret,
		"Cookie":                          "doxland_session=stolen",
		"Authorization":                   "Bearer not-for-tgbot",
		"X-Doxland-Actor":                 "service:pay",
	}
}

func TestTelegramHookIsNotFoundWithoutTheUpstream(t *testing.T) {
	h := newHarness(t, harnessOpts{})
	for _, method := range []string{"GET", "HEAD", "POST", "PUT", "DELETE"} {
		r := h.do(t, method, tgHookPath, strings.NewReader(`{"update_id":1}`), hookHeaders())
		if r.StatusCode != http.StatusNotFound {
			t.Errorf("%s %s: %d", method, tgHookPath, r.StatusCode)
		}
	}
	if h.webSeen.count() != 0 || h.coreSeen.count() != 0 {
		t.Fatalf("the hook reached web %d or core %d", h.webSeen.count(), h.coreSeen.count())
	}
	if h.m.RouteRequests.Value(tgHookPath, "4xx") != 5 {
		t.Fatalf("hook refusals not counted under %s", tgHookPath)
	}
}

func TestTelegramHookForwardsPostsOnly(t *testing.T) {
	tg := &seen{}
	h := newHarness(t, harnessOpts{tgHandler: telegramUpstream(tg)})
	body := `{"update_id":42,"message":{"text":"/start"}}`
	r := h.do(t, "POST", tgHookPath, strings.NewReader(body), hookHeaders())
	if r.StatusCode != http.StatusOK {
		t.Fatalf("hook post: %d", r.StatusCode)
	}
	for _, name := range []string{"Set-Cookie", "X-Doxland-Internal"} {
		if r.Header.Get(name) != "" {
			t.Errorf("response kept %s", name)
		}
	}
	req, got := tg.last(t)
	if req.URL.Path != tgHookPath || string(got) != body {
		t.Fatalf("forwarded %s %q", req.URL.Path, got)
	}
	if req.Header.Get("X-Telegram-Bot-Api-Secret-Token") != hookSecret {
		t.Fatal("secret token not forwarded unchanged")
	}
	for _, name := range []string{"Cookie", "Authorization", "X-Doxland-Actor"} {
		if req.Header.Get(name) != "" {
			t.Errorf("%s reached tgbot", name)
		}
	}
	for _, method := range []string{"GET", "HEAD", "PUT", "DELETE", "PATCH"} {
		if r := h.do(t, method, tgHookPath, nil, hookHeaders()); r.StatusCode != http.StatusNotFound {
			t.Errorf("%s: %d", method, r.StatusCode)
		}
	}
	for _, p := range []string{"/tg/hook/", "/tg/hook2", "/tg", "/TG/HOOK"} {
		h.do(t, "POST", p, strings.NewReader(body), hookHeaders())
	}
	if tg.count() != 1 {
		t.Fatalf("tgbot saw %d requests, want the one exact POST", tg.count())
	}
	if h.m.Requests.Value("tg", "POST", "2xx") != 1 || h.m.RouteRequests.Value(tgHookPath, "2xx") != 1 {
		t.Fatal("hook not counted under upstream tg and its template")
	}
	if strings.Contains(h.logs.String(), hookSecret) {
		t.Fatal("logs contain the webhook secret")
	}
}

func TestTelegramHookBodyCap(t *testing.T) {
	h := newHarness(t, harnessOpts{tgHandler: func(w http.ResponseWriter, r *http.Request) {
		_, _ = io.Copy(io.Discard, r.Body)
		w.WriteHeader(http.StatusOK)
	}})
	exact := bytes.Repeat([]byte("a"), limitTgHook)
	if r := h.do(t, "POST", tgHookPath, bytes.NewReader(exact), hookHeaders()); r.StatusCode != http.StatusOK {
		t.Fatalf("256 KiB refused: %d", r.StatusCode)
	}
	over := bytes.Repeat([]byte("a"), limitTgHook+1)
	if r := h.do(t, "POST", tgHookPath, bytes.NewReader(over), hookHeaders()); r.StatusCode != http.StatusRequestEntityTooLarge {
		t.Fatalf("declared oversize: %d", r.StatusCode)
	}
	chunked := "POST " + tgHookPath + " HTTP/1.1\r\nHost: a\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n" +
		strconv.FormatInt(int64(limitTgHook+1), 16) + "\r\n" + strings.Repeat("a", limitTgHook+1) + "\r\n0\r\n\r\n"
	if r := h.raw(t, chunked); r.StatusCode != http.StatusRequestEntityTooLarge {
		t.Fatalf("streamed oversize: %d", r.StatusCode)
	}
}

func TestTelegramHookHasItsOwnRateClass(t *testing.T) {
	h := newHarness(t, harnessOpts{tgHandler: telegramUpstream(&seen{})})
	allowed := 0
	var last *http.Response
	for range 110 {
		last = h.do(t, "POST", tgHookPath, strings.NewReader(`{"update_id":1}`), hookHeaders())
		if last.StatusCode == http.StatusTooManyRequests {
			break
		}
		allowed++
	}
	if allowed != 100 || h.m.RateLimited.Value("tg") != 1 || last.Header.Get("Retry-After") == "" {
		t.Fatalf("allowed %d hook posts, tg limited %d", allowed, h.m.RateLimited.Value("tg"))
	}
	if h.m.RateLimited.Value("write") != 0 {
		t.Fatal("hook posts spent the write budget")
	}
	if r := h.do(t, "POST", "/p/Ab3dE5gH9jK1/edit", strings.NewReader("x"), nil); r.StatusCode != http.StatusOK {
		t.Fatalf("a site write shares the tg budget: %d", r.StatusCode)
	}
}

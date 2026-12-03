package gateway

import (
	"net/http"
	"strings"
	"testing"
)

func FuzzAPIMatch(f *testing.F) {
	for _, seed := range []string{"/api/v1/pastes/Ab3dE5gH9jK1", "/api/v1/events", "/api/v1//x", "/api/v1/" + strings.Repeat("a/", 20), "/api/v2/x", "/api/v1/me/preferences"} {
		f.Add(seed, "doxland_session=x; a=b", "Bearer dxe_"+strings.Repeat("A", 43))
	}
	idx := buildAPIIndex(apiRouteTable)
	f.Fuzz(func(t *testing.T, path, cookie, auth string) {
		r := idx.match(path)
		if r != nil {
			rest := strings.TrimPrefix(path, apiPrefix+"/")
			parts := strings.Split(rest, "/")
			if len(parts) != len(r.segments) {
				t.Fatalf("%q matched %s with %d segments", path, r.template, len(r.segments))
			}
			for i, seg := range r.segments {
				if seg != "" && seg != parts[i] {
					t.Fatalf("%q matched %s at segment %d", path, r.template, i)
				}
			}
		}
		h := http.Header{}
		h.Set("Cookie", cookie)
		_ = hasSessionCookie(h)
		if validEventToken([]string{auth}) && (!strings.HasPrefix(auth, "Bearer dxe_") || len(auth) != len("Bearer dxe_")+bearerChars) {
			t.Fatalf("accepted %q", auth)
		}
	})
}

package channel

import (
	"reflect"
	"testing"
	"time"

	"doxland/tgbot/internal/announce"
	"doxland/tgbot/internal/coreclient"
	"doxland/tgbot/internal/render"
)

func facts(rank *string) *coreclient.Facts {
	t, f, n := true, false, int64(0)
	status, vis, verdict := "active", "public", "clean"
	title := "x"
	rev := int64(1)
	created := "2026-11-03T09:00:00Z"
	return &coreclient.Facts{PasteID: "Ab3dE5gH9jK1", Exists: &t, Status: &status, Visibility: &vis, Encrypted: &f, HasPassword: &f,
		BurnAfterRead: &f, CreatedAt: &created, Created: time.Date(2026, 11, 3, 9, 0, 0, 0, time.UTC), Revision: &rev, Title: &title,
		Author:  &coreclient.Author{UserID: "0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b", Username: "alice_01", Rank: rank, Banned: &f, Restricted: &f},
		Verdict: &verdict, BlockingFlags: []string{}, OpenReports: &n, SevereReports: &n, Suppressed: &f}
}

func TestRankNeverReachesDecide(t *testing.T) {
	rich, elite := "rich", "elite"
	base := ToDecide(facts(nil))
	for _, r := range []*string{&rich, &elite} {
		if !reflect.DeepEqual(ToDecide(facts(r)), base) {
			t.Fatalf("rank %s changes the decision input", *r)
		}
	}
	typ := reflect.TypeFor[announce.Facts]()
	for i := range typ.NumField() {
		if typ.Field(i).Name == "Rank" || typ.Field(i).Name == "AuthorRank" {
			t.Fatal("announce.Facts carries a rank")
		}
	}
	it := Item(facts(&elite), map[string]render.Author{})
	if it.Rank != "elite" || it.Author.Kind != render.AuthorProfile {
		t.Fatalf("%+v", it)
	}
	if ToDecide(nil).Exists {
		t.Fatal("missing facts read as an existing paste")
	}
}

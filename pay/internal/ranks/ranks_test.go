package ranks

import "testing"

func reference(gs []Grant) string {
	hasElite, hasRich, upgrade := false, false, false
	for _, g := range gs {
		if !g.Active {
			continue
		}
		switch {
		case g.Kind == "upgrade":
			upgrade = true
		case g.Rank == Elite:
			hasElite = true
		case g.Rank == Rich:
			hasRich = true
		}
	}
	switch {
	case hasElite:
		return Elite
	case hasRich && upgrade:
		return Elite
	case hasRich:
		return Rich
	}
	return None
}

func TestEffectiveEveryCombination(t *testing.T) {
	kinds := []Grant{{Rank: Rich, Kind: "purchase"}, {Rank: Elite, Kind: "purchase"}, {Rank: Rich, Kind: "admin"},
		{Rank: Elite, Kind: "admin"}, {Rank: Elite, Kind: "upgrade"}}
	var walk func(i int, acc []Grant)
	count := 0
	walk = func(i int, acc []Grant) {
		if i == len(kinds) {
			count++
			if got, want := Effective(acc), reference(acc); got != want {
				t.Fatalf("%v: %s want %s", acc, got, want)
			}
			return
		}
		for n := 0; n <= 3; n++ {
			for active := 0; active <= n; active++ {
				next := append([]Grant{}, acc...)
				for j := 0; j < n; j++ {
					g := kinds[i]
					g.Active = j < active
					next = append(next, g)
				}
				walk(i+1, next)
			}
		}
	}
	walk(0, nil)
	if count < 10000 {
		t.Fatalf("only %d combinations", count)
	}
}

func TestProductRules(t *testing.T) {
	cases := []struct {
		product, rank string
		ok            bool
	}{{"rich", None, true}, {"elite", None, true}, {"upgrade", None, false}, {"rich", Rich, false}, {"elite", Rich, false},
		{"upgrade", Rich, true}, {"upgrade", Elite, false}, {"rich", Elite, false}, {"bogus", None, false}}
	for _, c := range cases {
		if ProductAllowed(c.product, c.rank) != c.ok {
			t.Errorf("%s at %s", c.product, c.rank)
		}
	}
}

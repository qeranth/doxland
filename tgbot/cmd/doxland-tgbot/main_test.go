package main

import (
	"bytes"
	"testing"
	"time"

	"doxland/tgbot/internal/botapi"
	"doxland/tgbot/internal/config"
	"doxland/tgbot/internal/i18n"
)

func TestUsage(t *testing.T) {
	for _, args := range [][]string{{"serve"}, {"migrate", "now"}, {"--help"}} {
		if code := run(args); code != 2 {
			t.Errorf("%v: exit %d", args, code)
		}
	}
}

func TestCommandSets(t *testing.T) {
	catalog, err := i18n.Embedded()
	if err != nil {
		t.Fatal(err)
	}
	a := &app{catalog: catalog}
	sets := a.commandSets()
	if len(sets) != len(config.Locales) || sets[0].language != "" {
		t.Fatalf("%d sets", len(sets))
	}
	seen := map[string]bool{}
	for _, s := range sets {
		if seen[s.language] || len(s.commands) != len(commandNames) {
			t.Fatalf("set %q", s.language)
		}
		seen[s.language] = true
		for _, c := range s.commands {
			if c.Description == "" || len([]rune(c.Description)) > 256 {
				t.Fatalf("%s %s", s.language, c.Command)
			}
		}
	}
	if !seen["tr"] || !seen["tl"] || !seen["pt"] || !seen["zh"] || seen["en"] {
		t.Fatalf("languages %v", seen)
	}
	h1 := CommandsHash(sets)
	if !bytes.Equal(h1, CommandsHash(a.commandSets())) || len(h1) != 32 {
		t.Fatal("hash not stable")
	}
	sets[3].commands[0] = botapi.BotCommand{Command: "start", Description: "changed"}
	if bytes.Equal(h1, CommandsHash(sets)) {
		t.Fatal("hash ignores descriptions")
	}
}

func TestNextAt(t *testing.T) {
	now := time.Date(2026, 11, 3, 3, 20, 0, 0, time.UTC)
	if got := nextAt(now, 3, 20); !got.Equal(now.Add(24 * time.Hour)) {
		t.Fatalf("%v", got)
	}
	if got := nextAt(now, 4, 10); !got.Equal(time.Date(2026, 11, 3, 4, 10, 0, 0, time.UTC)) {
		t.Fatalf("%v", got)
	}
}

func TestLongDailyJobDoesNotSkipTheOthers(t *testing.T) {
	day := time.Date(2026, 11, 3, 0, 0, 0, 0, time.UTC)
	jobs := []dailyJob{{hour: 3, minute: 20}, {hour: 4, minute: 10}, {hour: 4, minute: 40}}
	scheduleDaily(jobs, day)
	var order []int
	now := day
	for range 4 {
		i := earliestDaily(jobs)
		order = append(order, i)
		if jobs[i].at.After(now) {
			now = jobs[i].at
		}
		if i == 0 {
			now = now.Add(2 * time.Hour)
		}
		jobs[i].at = nextAt(now, jobs[i].hour, jobs[i].minute)
	}
	if len(order) != 4 || order[0] != 0 || order[1] != 1 || order[2] != 2 || order[3] != 0 {
		t.Fatalf("order %v", order)
	}
	if !jobs[0].at.Equal(day.Add(48*time.Hour + 3*time.Hour + 20*time.Minute)) {
		t.Fatalf("refresh next at %v", jobs[0].at)
	}
}

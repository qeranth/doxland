package oracle

import (
	"context"
	"encoding/json"
	"errors"
	"log/slog"
	"net/http"
	"net/url"
	"slices"
	"strings"
	"sync"
	"time"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgxpool"

	"doxland/pay/internal/clock"
	"doxland/pay/internal/db"
	"doxland/pay/internal/money"
	"doxland/pay/internal/registry"
	"doxland/pay/internal/upstream"
)

const (
	Window       = 120 * time.Second
	OutlierBps   = 200
	PegLow       = 99000000
	PegHigh      = 101000000
	PegRate      = 100000000
	responseCap  = 64 << 10
	fetchTimeout = 5 * time.Second
)

var (
	ErrUnavailable = errors.New("oracle: price unavailable")
	ErrDepeg       = errors.New("oracle: stablecoin off its peg")
)

type Sample struct {
	Asset      string
	Source     string
	RateE8     int64
	ObservedAt time.Time
}

type Snapshot struct {
	Asset         string
	MedianE8      int64
	Sources       []string
	DispersionBps int64
	State         string
	ComputedAt    time.Time
}

func median(v []int64) int64 {
	s := slices.Clone(v)
	slices.Sort(s)
	n := len(s)
	if n%2 == 1 {
		return s[n/2]
	}
	return s[n/2-1] + (s[n/2]-s[n/2-1])/2
}

func Compute(asset string, samples []Sample, now time.Time) Snapshot {
	newest := map[string]Sample{}
	for _, s := range samples {
		if s.Asset != asset || now.Sub(s.ObservedAt) > Window || s.ObservedAt.After(now.Add(5*time.Second)) {
			continue
		}
		if cur, ok := newest[s.Source]; !ok || s.ObservedAt.After(cur.ObservedAt) {
			newest[s.Source] = s
		}
	}
	snap := Snapshot{Asset: asset, ComputedAt: now, Sources: []string{}}
	if len(newest) == 0 {
		snap.State = "stale"
		return snap
	}
	var all []int64
	for _, s := range newest {
		all = append(all, s.RateE8)
	}
	m := median(all)
	var survivors []int64
	for _, src := range sortedKeys(newest) {
		r := newest[src].RateE8
		diff := r - m
		if diff < 0 {
			diff = -diff
		}
		if diff*10000 <= OutlierBps*m {
			survivors = append(survivors, r)
			snap.Sources = append(snap.Sources, src)
		}
	}
	if len(survivors) == 0 {
		snap.MedianE8 = m
		snap.State = "disagree"
		return snap
	}
	snap.MedianE8 = median(survivors)
	lo, hi := slices.Min(survivors), slices.Max(survivors)
	snap.DispersionBps = (hi - lo) * 10000 / snap.MedianE8
	snap.State = "live"
	if len(survivors) < 2 {
		snap.State = "disagree"
	}
	if registry.IsStableCode(asset) && snap.State == "live" && (snap.MedianE8 < PegLow || snap.MedianE8 > PegHigh) {
		snap.State = "depeg"
	}
	return snap
}

func sortedKeys(m map[string]Sample) []string {
	keys := make([]string, 0, len(m))
	for k := range m {
		keys = append(keys, k)
	}
	slices.Sort(keys)
	return keys
}

func Spread(snap Snapshot) int {
	if registry.IsStableCode(snap.Asset) {
		return 0
	}
	return int(min(max(2*snap.DispersionBps, 100), 500))
}

type Quote struct {
	ID         string
	RateE8     int64
	SpreadBps  int
	Sources    []string
	SnapshotAt time.Time
}

func LoadSnapshot(ctx context.Context, q interface {
	QueryRow(context.Context, string, ...any) pgx.Row
}, asset string) (Snapshot, bool, error) {
	var s Snapshot
	err := q.QueryRow(ctx, `SELECT asset, median_e8, sources, dispersion_bps, state, computed_at FROM rate_snapshots
        WHERE asset = $1`, asset).Scan(&s.Asset, &s.MedianE8, &s.Sources, &s.DispersionBps, &s.State, &s.ComputedAt)
	if errors.Is(err, pgx.ErrNoRows) {
		return s, false, nil
	}
	return s, err == nil, db.Op("oracle: load a snapshot", err)
}

func Usable(s Snapshot, now time.Time) error {
	if now.Sub(s.ComputedAt) > Window || s.State == "stale" || s.State == "disagree" {
		return ErrUnavailable
	}
	if s.State == "depeg" {
		return ErrDepeg
	}
	if s.State != "live" {
		return ErrUnavailable
	}
	return nil
}

func Current(ctx context.Context, q interface {
	QueryRow(context.Context, string, ...any) pgx.Row
}, asset string, now time.Time) (rateE8 int64, spread int, err error) {
	s, ok, err := LoadSnapshot(ctx, q, asset)
	if err != nil {
		return 0, 0, err
	}
	if !ok {
		return 0, 0, ErrUnavailable
	}
	if err := Usable(s, now); err != nil {
		return 0, 0, err
	}
	if registry.IsStableCode(asset) {
		return PegRate, 0, nil
	}
	return s.MedianE8, Spread(s), nil
}

func NewQuote(ctx context.Context, tx pgx.Tx, a registry.Asset, now time.Time) (Quote, error) {
	s, ok, err := LoadSnapshot(ctx, tx, a.Code)
	if err != nil {
		return Quote{}, err
	}
	if !ok {
		return Quote{}, ErrUnavailable
	}
	if err := Usable(s, now); err != nil {
		return Quote{}, err
	}
	q := Quote{RateE8: s.MedianE8, SpreadBps: Spread(s), Sources: s.Sources, SnapshotAt: s.ComputedAt}
	if a.Stable {
		q.RateE8, q.SpreadBps, q.Sources = PegRate, 0, []string{"peg"}
	}
	err = tx.QueryRow(ctx, `INSERT INTO quotes (asset_key, rate_e8, spread_bps, sources, snapshot_at, created_at)
        VALUES ($1, $2, $3, $4, $5, $6) RETURNING id`, a.Key, q.RateE8, q.SpreadBps, q.Sources, q.SnapshotAt, now).Scan(&q.ID)
	return q, err
}

type pair struct {
	request  string
	response []string
}

var (
	coinbasePairs = map[string]string{"BTC": "BTC", "LTC": "LTC", "ETH": "ETH", "POL": "POL", "SOL": "SOL", "USDT": "USDT", "USDC": "USDC"}
	krakenPairs   = map[string]pair{
		"BTC": {"XBTUSD", []string{"XXBTZUSD", "XBTUSD"}}, "LTC": {"LTCUSD", []string{"XLTCZUSD", "LTCUSD"}},
		"ETH": {"ETHUSD", []string{"XETHZUSD", "ETHUSD"}}, "POL": {"POLUSD", []string{"POLUSD"}},
		"TRX": {"TRXUSD", []string{"TRXUSD"}}, "SOL": {"SOLUSD", []string{"SOLUSD"}}, "TON": {"TONUSD", []string{"TONUSD"}},
		"USDT": {"USDTUSD", []string{"USDTZUSD", "USDTUSD"}}, "USDC": {"USDCUSD", []string{"USDCUSD"}},
	}
	binancePairs = map[string]string{"BTC": "BTCUSDT", "LTC": "LTCUSDT", "ETH": "ETHUSDT", "BNB": "BNBUSDT", "POL": "POLUSDT",
		"TRX": "TRXUSDT", "SOL": "SOLUSDT", "TON": "TONUSDT", "USDC": "USDCUSDT"}
	coingeckoIDs = map[string]string{"BTC": "bitcoin", "LTC": "litecoin", "ETH": "ethereum", "BNB": "binancecoin",
		"POL": "polygon-ecosystem-token", "TRX": "tron", "SOL": "solana", "TON": "the-open-network", "USDT": "tether",
		"USDC": "usd-coin"}
)

func Coverage(source string) []string {
	var m map[string]bool
	switch source {
	case "coinbase":
		m = keys(coinbasePairs)
	case "kraken":
		m = map[string]bool{}
		for k := range krakenPairs {
			m[k] = true
		}
	case "binance":
		m = keys(binancePairs)
	case "coingecko":
		m = keys(coingeckoIDs)
	}
	var out []string
	for _, a := range registry.AssetCodes {
		if m[a] {
			out = append(out, a)
		}
	}
	return out
}

func keys(m map[string]string) map[string]bool {
	out := map[string]bool{}
	for k := range m {
		out[k] = true
	}
	return out
}

type Oracle struct {
	Pool    *pgxpool.Pool
	URLs    map[string]*url.URL
	Client  *http.Client
	Clock   clock.Clock
	Log     *slog.Logger
	Observe func(snap Snapshot)
	mu      sync.Mutex
	paused  map[string]time.Time
}

func (o *Oracle) pausedUntil(src string) time.Time {
	o.mu.Lock()
	defer o.mu.Unlock()
	return o.paused[src]
}

func (o *Oracle) pause(src string, d time.Duration) {
	o.mu.Lock()
	defer o.mu.Unlock()
	if o.paused == nil {
		o.paused = map[string]time.Time{}
	}
	o.paused[src] = o.Clock.Now().Add(d)
}

func (o *Oracle) Round(ctx context.Context) error {
	now := o.Clock.Now()
	var wg sync.WaitGroup
	var mu sync.Mutex
	var samples []Sample
	for src, base := range o.URLs {
		if now.Before(o.pausedUntil(src)) {
			continue
		}
		wg.Add(1)
		go func(src string, base *url.URL) {
			defer wg.Done()
			got, err := o.fetch(ctx, src, base, now)
			if err != nil {
				var ue *upstream.Error
				if errors.As(err, &ue) && ue.Kind == upstream.KindRateLimited {
					ra := ue.RetryAfter
					if ra <= 0 {
						ra = 30 * time.Second
					}
					o.pause(src, min(max(ra, 2*time.Second), 300*time.Second))
				}
				o.Log.Warn("oracle_source_failed", "source", src, "kind", string(upstream.KindOf(err)))
			}
			mu.Lock()
			samples = append(samples, got...)
			mu.Unlock()
		}(src, base)
	}
	wg.Wait()
	for _, s := range samples {
		if now.Sub(s.ObservedAt) > Window {
			continue
		}
		if _, err := o.Pool.Exec(ctx, `INSERT INTO rate_samples (asset, source, rate_e8, observed_at) VALUES ($1, $2, $3, $4)
            ON CONFLICT DO NOTHING`, s.Asset, s.Source, s.RateE8, s.ObservedAt); err != nil {
			return err
		}
	}
	return o.Recompute(ctx)
}

func (o *Oracle) Recompute(ctx context.Context) error {
	now := o.Clock.Now()
	rows, err := o.Pool.Query(ctx, `SELECT asset, source, rate_e8, observed_at FROM rate_samples WHERE observed_at > $1`, now.Add(-Window))
	if err != nil {
		return err
	}
	recent, err := pgx.CollectRows(rows, func(r pgx.CollectableRow) (Sample, error) {
		var s Sample
		err := r.Scan(&s.Asset, &s.Source, &s.RateE8, &s.ObservedAt)
		return s, err
	})
	if err != nil {
		return err
	}
	for _, asset := range registry.AssetCodes {
		snap := Compute(asset, recent, now)
		if snap.MedianE8 == 0 {
			if _, err := o.Pool.Exec(ctx, `UPDATE rate_snapshots SET state = 'stale', sources = '{}', computed_at = $2
                WHERE asset = $1`, asset, now); err != nil {
				return err
			}
		} else if _, err := o.Pool.Exec(ctx, `INSERT INTO rate_snapshots (asset, median_e8, sources, dispersion_bps, state, computed_at)
            VALUES ($1, $2, $3, $4, $5, $6) ON CONFLICT (asset) DO UPDATE SET median_e8 = EXCLUDED.median_e8,
            sources = EXCLUDED.sources, dispersion_bps = EXCLUDED.dispersion_bps, state = EXCLUDED.state,
            computed_at = EXCLUDED.computed_at`, asset, snap.MedianE8, snap.Sources, snap.DispersionBps, snap.State, now); err != nil {
			return err
		}
		if o.Observe != nil {
			o.Observe(snap)
		}
	}
	return nil
}

func (o *Oracle) Prune(ctx context.Context) error {
	_, err := o.Pool.Exec(ctx, `DELETE FROM rate_samples WHERE observed_at < $1`, o.Clock.Now().Add(-7*24*time.Hour))
	return db.Op("oracle: prune samples", err)
}

func (o *Oracle) get(ctx context.Context, base *url.URL, path string, q url.Values) (upstream.Result, error) {
	cctx, cancel := context.WithTimeout(ctx, fetchTimeout)
	defer cancel()
	return upstream.Do(cctx, o.Client, http.MethodGet, upstream.Join(base, path, q), nil, responseCap, nil)
}

func observedAt(res upstream.Result, now time.Time) time.Time {
	if !res.LastModified.IsZero() && res.LastModified.Before(now) {
		return res.LastModified
	}
	return now
}

func (o *Oracle) fetch(ctx context.Context, src string, base *url.URL, now time.Time) ([]Sample, error) {
	switch src {
	case "coinbase":
		return o.fetchCoinbase(ctx, base, now)
	case "kraken":
		return o.fetchKraken(ctx, base, now)
	case "binance":
		return o.fetchBinance(ctx, base, now)
	case "coingecko":
		return o.fetchCoingecko(ctx, base, now)
	}
	return nil, upstream.Malformed()
}

func (o *Oracle) fetchCoinbase(ctx context.Context, base *url.URL, now time.Time) ([]Sample, error) {
	var out []Sample
	var firstErr error
	for _, asset := range Coverage("coinbase") {
		res, err := o.get(ctx, base, "/v2/prices/"+coinbasePairs[asset]+"-USD/spot", nil)
		if err != nil {
			firstErr = cmpErr(firstErr, err)
			if upstream.KindOf(err) == upstream.KindRateLimited {
				break
			}
			continue
		}
		rate, err := ParseCoinbase(res.Body, coinbasePairs[asset])
		if err != nil {
			firstErr = cmpErr(firstErr, err)
			continue
		}
		out = append(out, Sample{Asset: asset, Source: "coinbase", RateE8: rate, ObservedAt: observedAt(res, now)})
	}
	return out, firstErr
}

func cmpErr(cur, next error) error {
	if cur == nil || upstream.KindOf(next) == upstream.KindRateLimited {
		return next
	}
	return cur
}

func ParseCoinbase(body []byte, base string) (int64, error) {
	var doc struct {
		Data struct {
			Amount   string `json:"amount"`
			Base     string `json:"base"`
			Currency string `json:"currency"`
		} `json:"data"`
	}
	if err := upstream.DecodeStrict(body, &doc); err != nil {
		return 0, err
	}
	if doc.Data.Base != base || doc.Data.Currency != "USD" {
		return 0, upstream.Malformed()
	}
	rate, err := money.ParsePriceE8(doc.Data.Amount)
	if err != nil {
		return 0, upstream.Malformed()
	}
	return rate, nil
}

func (o *Oracle) fetchKraken(ctx context.Context, base *url.URL, now time.Time) ([]Sample, error) {
	assets := Coverage("kraken")
	var reqPairs []string
	for _, a := range assets {
		reqPairs = append(reqPairs, krakenPairs[a].request)
	}
	res, err := o.get(ctx, base, "/0/public/Ticker", url.Values{"pair": {strings.Join(reqPairs, ",")}})
	if err != nil {
		return nil, err
	}
	rates, err := ParseKraken(res.Body)
	if err != nil {
		return nil, err
	}
	var out []Sample
	for _, a := range assets {
		for _, key := range krakenPairs[a].response {
			if r, ok := rates[key]; ok {
				out = append(out, Sample{Asset: a, Source: "kraken", RateE8: r, ObservedAt: observedAt(res, now)})
				break
			}
		}
	}
	return out, nil
}

func ParseKraken(body []byte) (map[string]int64, error) {
	var doc struct {
		Error  []string `json:"error"`
		Result map[string]struct {
			C []string `json:"c"`
		} `json:"result"`
	}
	if err := upstream.DecodeStrict(body, &doc); err != nil {
		return nil, err
	}
	if len(doc.Error) > 0 {
		return nil, upstream.Malformed()
	}
	out := map[string]int64{}
	for k, v := range doc.Result {
		if len(v.C) < 1 {
			return nil, upstream.Malformed()
		}
		r, err := money.ParsePriceE8(v.C[0])
		if err != nil {
			return nil, upstream.Malformed()
		}
		out[k] = r
	}
	return out, nil
}

func (o *Oracle) fetchBinance(ctx context.Context, base *url.URL, now time.Time) ([]Sample, error) {
	var out []Sample
	var firstErr error
	for _, asset := range Coverage("binance") {
		sym := binancePairs[asset]
		res, err := o.get(ctx, base, "/api/v3/ticker/price", url.Values{"symbol": {sym}})
		if err != nil {
			firstErr = cmpErr(firstErr, err)
			if upstream.KindOf(err) == upstream.KindRateLimited {
				break
			}
			continue
		}
		rate, err := ParseBinance(res.Body, sym)
		if err != nil {
			firstErr = cmpErr(firstErr, err)
			continue
		}
		out = append(out, Sample{Asset: asset, Source: "binance", RateE8: rate, ObservedAt: observedAt(res, now)})
	}
	return out, firstErr
}

func ParseBinance(body []byte, symbol string) (int64, error) {
	var doc struct {
		Symbol string `json:"symbol"`
		Price  string `json:"price"`
	}
	if err := upstream.DecodeStrict(body, &doc); err != nil {
		return 0, err
	}
	if doc.Symbol != symbol {
		return 0, upstream.Malformed()
	}
	rate, err := money.ParsePriceE8(doc.Price)
	if err != nil {
		return 0, upstream.Malformed()
	}
	return rate, nil
}

func (o *Oracle) fetchCoingecko(ctx context.Context, base *url.URL, now time.Time) ([]Sample, error) {
	assets := Coverage("coingecko")
	var idsList []string
	for _, a := range assets {
		idsList = append(idsList, coingeckoIDs[a])
	}
	res, err := o.get(ctx, base, "/api/v3/simple/price", url.Values{"ids": {strings.Join(idsList, ",")},
		"vs_currencies": {"usd"}, "include_last_updated_at": {"true"}})
	if err != nil {
		return nil, err
	}
	rates, err := ParseCoingecko(res.Body)
	if err != nil {
		return nil, err
	}
	var out []Sample
	for _, a := range assets {
		if r, ok := rates[coingeckoIDs[a]]; ok {
			at := observedAt(res, now)
			if !r.updated.IsZero() && r.updated.Before(at) {
				at = r.updated
			}
			out = append(out, Sample{Asset: a, Source: "coingecko", RateE8: r.rate, ObservedAt: at})
		}
	}
	return out, nil
}

type geckoRate struct {
	rate    int64
	updated time.Time
}

func ParseCoingecko(body []byte) (map[string]geckoRate, error) {
	var doc map[string]struct {
		USD           json.Number `json:"usd"`
		LastUpdatedAt json.Number `json:"last_updated_at"`
	}
	if err := upstream.DecodeStrict(body, &doc); err != nil {
		return nil, err
	}
	out := map[string]geckoRate{}
	for id, v := range doc {
		r, err := money.ParsePriceE8(string(v.USD))
		if err != nil {
			return nil, upstream.Malformed()
		}
		g := geckoRate{rate: r}
		if v.LastUpdatedAt != "" {
			ts, err := v.LastUpdatedAt.Int64()
			if err != nil || ts <= 0 {
				return nil, upstream.Malformed()
			}
			g.updated = time.Unix(ts, 0).UTC()
		}
		out[id] = g
	}
	return out, nil
}

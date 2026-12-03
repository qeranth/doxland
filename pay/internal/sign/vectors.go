package sign

import (
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
)

type Vector struct {
	Name           string `json:"name"`
	Server         string `json:"server"`
	Prefix         string `json:"prefix"`
	KeyID          string `json:"key_id"`
	Method         string `json:"method"`
	Path           string `json:"path"`
	Query          string `json:"query"`
	Timestamp      string `json:"timestamp"`
	Nonce          string `json:"nonce"`
	Actor          string `json:"actor"`
	ActorName      string `json:"actor_name"`
	ClientIP       string `json:"client_ip"`
	Body           string `json:"body"`
	KeyHex         string `json:"key_hex"`
	CanonicalQuery string `json:"canonical_query"`
	BodySHA256     string `json:"body_sha256"`
	Canonical      string `json:"canonical"`
	Signature      string `json:"signature"`
}

type VectorFile struct {
	Description string   `json:"description"`
	Prefixes    []string `json:"prefixes"`
	Requests    []Vector `json:"requests"`
}

func keyFor(n byte) string {
	b := make([]byte, 32)
	for i := range b {
		b[i] = n + byte(i)
	}
	return hex.EncodeToString(b)
}

func Vectors() ([]byte, error) {
	base := []Vector{
		{Name: "pay_get_catalog_anon", Server: "pay", Prefix: PrefixPay, KeyID: "web-1", Method: "GET", Path: "/internal/v1/catalog",
			Timestamp: "1793426600", Nonce: "AAECAwQFBgcICQoLDA0ODw", Actor: "anon", ActorName: "-", ClientIP: "-", KeyHex: keyFor(0x10)},
		{Name: "pay_post_order_user", Server: "pay", Prefix: PrefixPay, KeyID: "web-1", Method: "POST", Path: "/internal/v1/orders",
			Timestamp: "1793426601", Nonce: "EBESExQVFhcYGRobHB0eHw", Actor: "user:0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b:user",
			ActorName: "alice_01", ClientIP: "-", KeyHex: keyFor(0x10),
			Body: `{"product":"rich","method":"crypto","network":"tron","asset":"USDT","use_credit":false,"idempotency_key":"Zm9ybS10b2tlbi0wMDAwMDAwMQ","origin":"site","locale":"tr"}`},
		{Name: "pay_admin_orders_query_sorted", Server: "pay", Prefix: PrefixPay, KeyID: "web-1", Method: "GET",
			Path: "/internal/v1/admin/orders", Query: "state=review&limit=20&after=", Timestamp: "1793426602",
			Nonce: "ICEiIyQlJicoKSorLC0uLw", Actor: "user:0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5c:admin", ActorName: "qa_admin",
			ClientIP: "-", KeyHex: keyFor(0x10)},
		{Name: "pay_stars_payment_tgbot", Server: "pay", Prefix: PrefixPay, KeyID: "tgbot-1", Method: "POST",
			Path: "/internal/v1/stars/payments", Timestamp: "1793426603", Nonce: "MDEyMzQ1Njc4OTo7PD0-Pw", Actor: "service:tgbot",
			ActorName: "-", ClientIP: "-", KeyHex: keyFor(0x30),
			Body: `{"charge_id":"stxABC_123","provider_charge_id":null,"order_id":"0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a60","payer_tg_id":123456789,"stars":1000,"source":"update"}`},
		{Name: "tg_invoice_link_pay", Server: "tgbot", Prefix: PrefixTg, KeyID: "pay-1", Method: "POST",
			Path: "/internal/v1/stars/invoice-links", Timestamp: "1793426604", Nonce: "QEFCQ0RFRkdISUpLTE1OTw", Actor: "service:pay",
			ActorName: "-", ClientIP: "-", KeyHex: keyFor(0x50),
			Body: `{"order_id":"0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a60","user_id":"0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b","username":"alice_01","product":"rich","rank_to":"rich","stars":1000,"expires_at":"2026-11-03T12:00:00Z","locale":"en"}`},
		{Name: "tg_links_web_user", Server: "tgbot", Prefix: PrefixTg, KeyID: "web-1", Method: "GET",
			Path: "/internal/v1/links/0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b", Timestamp: "1793426605", Nonce: "UFFSU1RVVldYWVpbXF1eXw",
			Actor: "user:0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b:user", ActorName: "alice_01", ClientIP: "-", KeyHex: keyFor(0x70)},
		{Name: "core_rank_push_pay", Server: "core", Prefix: PrefixCore, KeyID: "pay-1", Method: "PUT",
			Path: "/internal/v1/accounts/0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b/rank", Timestamp: "1793426606",
			Nonce: "YGFiY2RlZmdoaWprbG1ubw", Actor: "service:pay", ActorName: "-", ClientIP: "-", KeyHex: keyFor(0x90),
			Body: `{"rank":"rich","version":3,"changed_at":"2026-11-03T10:00:00Z"}`},
		{Name: "core_channel_feed_announcer", Server: "core", Prefix: PrefixCore, KeyID: "tgbot-1", Method: "GET",
			Path: "/internal/v1/channel/feed", Query: "limit=500&after=42", Timestamp: "1793426607", Nonce: "cHFyc3R1dnd4eXp7fH1-fw",
			Actor: "service:announcer", ActorName: "-", ClientIP: "-", KeyHex: keyFor(0xb0)},
		{Name: "pay_query_utf8_and_plus", Server: "pay", Prefix: PrefixPay, KeyID: "web-2", Method: "GET",
			Path: "/internal/v1/admin/ranks", Query: "rank=elite&after=%C5%9Fx+y%20z&limit=5", Timestamp: "1793426608",
			Nonce: "gIGCg4SFhoeIiYqLjI2Ojw", Actor: "user:0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5c:admin", ActorName: "qa_admin",
			ClientIP: "-", KeyHex: keyFor(0xd0)},
	}
	for i := range base {
		v := &base[i]
		_, cq, err := ParseQuery(v.Query)
		if err != nil {
			return nil, err
		}
		v.CanonicalQuery = cq
		sum := sha256.Sum256([]byte(v.Body))
		v.BodySHA256 = hex.EncodeToString(sum[:])
		v.Canonical, err = Canonical(Request{Prefix: v.Prefix, Method: v.Method, Path: v.Path, RawQuery: v.Query, Timestamp: v.Timestamp,
			Nonce: v.Nonce, KeyID: v.KeyID, Actor: v.Actor, ActorName: v.ActorName, ClientIP: v.ClientIP, Body: []byte(v.Body)})
		if err != nil {
			return nil, err
		}
		key, _ := hex.DecodeString(v.KeyHex)
		v.Signature = Sign(key, v.Canonical)
	}
	doc := VectorFile{
		Description: "Internal API request signing for core, pay and tgbot (SPEC sections 4.2 and 22.2.3). Each server has its own canonical prefix; client IP is '-' on every call to pay and tgbot. Generated by doxland-pay vectors.",
		Prefixes:    []string{PrefixCore, PrefixPay, PrefixTg},
		Requests:    base,
	}
	out, err := json.MarshalIndent(doc, "", "  ")
	if err != nil {
		return nil, err
	}
	return append(out, '\n'), nil
}

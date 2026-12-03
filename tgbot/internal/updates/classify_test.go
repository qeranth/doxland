package updates

import (
	"encoding/json"
	"errors"
	"strings"
	"testing"
)

func classify(t *testing.T, raw string) Classified {
	t.Helper()
	u, err := Decode([]byte(raw))
	if err != nil {
		t.Fatalf("decode %s: %v", raw, err)
	}
	return Classify(u)
}

func TestClassifyKinds(t *testing.T) {
	from := `"from":{"id":42,"is_bot":false,"first_name":"Secret Name","last_name":"Hidden","username":"ayla_tg","language_code":"tr"}`
	cases := []struct {
		raw     string
		kind    string
		lane    string
		payload string
	}{
		{`{"update_id":1,"message":{"message_id":5,"date":1,"chat":{"id":42,"type":"private"},` + from + `,"text":"/start lk_abc","contact":{"phone_number":"+905551112233"}}}`,
			KindCommand, LaneInteractive, `{"from":{"id":42,"username":"ayla_tg","language_code":"tr"},"chat_id":42,"text":"/start lk_abc"}`},
		{`{"update_id":2,"callback_query":{"id":"cb1",` + from + `,"data":"ul:ok","message":{"message_id":9,"date":100,"chat":{"id":42,"type":"private"},"text":"confirm?"}}}`,
			KindCallback, LaneInteractive, `{"id":"cb1","from":{"id":42,"username":"ayla_tg","language_code":"tr"},"data":"ul:ok","message_id":9,"message_date":100,"chat_id":42}`},
		{`{"update_id":3,"pre_checkout_query":{"id":"pc1",` + from + `,"currency":"XTR","total_amount":1000,"invoice_payload":"s1.x"}}`,
			KindPreCheckout, LanePayment, `{"id":"pc1","from":{"id":42,"username":"ayla_tg","language_code":"tr"},"currency":"XTR","total_amount":1000,"invoice_payload":"s1.x"}`},
		{`{"update_id":4,"message":{"message_id":6,"date":1,"chat":{"id":42,"type":"private"},` + from + `,"successful_payment":{"currency":"XTR","total_amount":1000,"invoice_payload":"s1.x","telegram_payment_charge_id":"ch1","provider_payment_charge_id":""}}}`,
			KindPayment, LanePayment, `{"from":{"id":42,"username":"ayla_tg","language_code":"tr"},"currency":"XTR","total_amount":1000,"invoice_payload":"s1.x","telegram_payment_charge_id":"ch1","provider_payment_charge_id":null}`},
		{`{"update_id":5,"message":{"message_id":7,"date":1,"chat":{"id":42,"type":"private"},` + from + `,"refunded_payment":{"currency":"XTR","total_amount":1000,"invoice_payload":"s1.x","telegram_payment_charge_id":"ch1"}}}`,
			KindRefunded, LanePayment, `{"from":{"id":42,"username":"ayla_tg","language_code":"tr"},"currency":"XTR","total_amount":1000,"invoice_payload":"s1.x","telegram_payment_charge_id":"ch1"}`},
		{`{"update_id":6,"my_chat_member":{"chat":{"id":-100777,"type":"supergroup","title":"Some Group Name"},` + from + `,"date":1,"old_chat_member":{"status":"left","user":{"id":1,"is_bot":true,"first_name":"b"}},"new_chat_member":{"status":"member","user":{"id":1,"is_bot":true,"first_name":"b"}}}}`,
			KindMembership, LaneBackground, `{"chat_id":-100777,"chat_type":"supergroup","status":"member"}`},
		{`{"update_id":7,"message":{"message_id":8,"date":1,"chat":{"id":42,"type":"private"},` + from + `,"text":"hello, my phone is 555"}}`,
			KindCommand, LaneInteractive, `{"from":{"id":42,"username":"ayla_tg","language_code":"tr"},"chat_id":42,"text":""}`},
		{`{"update_id":14,"message":{"message_id":8,"date":1,"chat":{"id":42,"type":"private"},` + from + `,"sticker":{"file_id":"x"}}}`,
			KindCommand, LaneInteractive, `{"from":{"id":42,"username":"ayla_tg","language_code":"tr"},"chat_id":42,"text":""}`},
		{`{"update_id":8,"message":{"message_id":8,"date":1,"chat":{"id":-100777,"type":"group"},` + from + `,"text":"/start"}}`,
			KindIgnored, LaneBackground, `{}`},
		{`{"update_id":9,"message":{"message_id":8,"date":1,"chat":{"id":43,"type":"private"},"from":{"id":43,"is_bot":true,"first_name":"b"},"text":"/start"}}`,
			KindIgnored, LaneBackground, `{}`},
		{`{"update_id":10,"channel_post":{"message_id":8,"date":1,"chat":{"id":-100,"type":"channel"},"text":"x"}}`,
			KindIgnored, LaneBackground, `{}`},
		{`{"update_id":11,"edited_message":{"message_id":8}}`, KindIgnored, LaneBackground, `{}`},
		{`{"update_id":12,"callback_query":{"id":"cb2",` + from + `,"data":"` + strings.Repeat("x", 65) + `","message":{"message_id":9,"date":1,"chat":{"id":42,"type":"private"}}}}`,
			KindIgnored, LaneBackground, `{}`},
		{`{"update_id":13,"callback_query":{"id":"cb3",` + from + `,"data":"x","inline_message_id":"abc"}}`, KindIgnored, LaneBackground, `{}`},
	}
	for _, c := range cases {
		got := classify(t, c.raw)
		if got.Kind != c.kind || got.Lane != c.lane || string(got.Payload) != c.payload {
			t.Errorf("%s:\n got %s %s %s\nwant %s %s %s", c.raw[:40], got.Kind, got.Lane, got.Payload, c.kind, c.lane, c.payload)
		}
		for _, secret := range []string{"Secret Name", "Hidden", "+90555", "Some Group Name", "my phone"} {
			if strings.Contains(string(got.Payload), secret) {
				t.Errorf("payload keeps %q", secret)
			}
		}
	}
}

func TestCommandTextCut(t *testing.T) {
	long := "/start " + strings.Repeat("é", 400)
	raw, _ := json.Marshal(map[string]any{"update_id": 1, "message": map[string]any{"message_id": 1, "date": 1,
		"chat": map[string]any{"id": 5, "type": "private"}, "from": map[string]any{"id": 5, "is_bot": false, "first_name": "x"}, "text": long}})
	c := classify(t, string(raw))
	var cmd Command
	if err := json.Unmarshal(c.Payload, &cmd); err != nil || len([]rune(cmd.Text)) != 256 {
		t.Fatalf("%d %v", len([]rune(cmd.Text)), err)
	}
}

func TestDecodeBounds(t *testing.T) {
	if _, err := Decode([]byte(`{"update_id":1,"x":` + strings.Repeat("[", 17) + strings.Repeat("]", 17) + `}`)); !errors.Is(err, ErrMalformed) {
		t.Fatal("depth accepted")
	}
	if _, err := Decode([]byte(`{"update_id":1,"x":"[[[[[[[[[[[[[[[[[[[["}`)); err != nil {
		t.Fatal("brackets in strings counted")
	}
	if _, err := Decode(make([]byte, MaxUpdateBytes+1)); !errors.Is(err, ErrTooLarge) {
		t.Fatal("size accepted")
	}
	if _, err := Decode([]byte(`{"update_id":"1"}`)); !errors.Is(err, ErrMalformed) {
		t.Fatal("wrong type accepted")
	}
	if _, err := Decode([]byte(`{"update_id":1,"message":{"message_id":"x"}}`)); !errors.Is(err, ErrMalformed) {
		t.Fatal("wrong nested type accepted")
	}
	if _, err := Decode([]byte("{\"update_id\":1,\"x\":\"\xff\"}")); !errors.Is(err, ErrMalformed) {
		t.Fatal("invalid utf-8 accepted")
	}
	if _, err := Decode([]byte(`{"update_id":-1}`)); !errors.Is(err, ErrMalformed) {
		t.Fatal("negative id accepted")
	}
	u, err := Decode([]byte(`{"update_id":1,"brand_new_field":{"a":1}}`))
	if err != nil || Classify(u).Kind != KindIgnored {
		t.Fatal("unknown members must be ignored")
	}
}

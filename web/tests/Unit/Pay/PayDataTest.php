<?php

declare(strict_types=1);

namespace Tests\Unit\Pay;

use App\Pay\Data\Chains;
use App\Pay\Data\PayAccount;
use App\Pay\Data\PayAdminNetwork;
use App\Pay\Data\PayAdminTransfer;
use App\Pay\Data\PayCatalog;
use App\Pay\Data\PayCreditEntry;
use App\Pay\Data\PayHealth;
use App\Pay\Data\PayInvariants;
use App\Pay\Data\PayInvoice;
use App\Pay\Data\PayLedgerTxn;
use App\Pay\Data\PayOrder;
use App\Pay\Data\PayOrderSummary;
use App\Pay\Data\PayOverview;
use App\Pay\Data\PayPricePreview;
use App\Pay\Data\PayPriceSet;
use App\Pay\Data\PayReviewItem;
use App\Pay\Data\PayStarsPayment;
use App\Pay\PayUnavailable;
use App\Support\Internal\Reader;
use App\Support\Internal\ServiceAuditEntry;
use App\Telegram\Data\TgAnnouncement;
use App\Telegram\Data\TgLink;
use App\Telegram\Data\TgLinkToken;
use App\Telegram\Data\TgStatus;
use App\Telegram\TgUnavailable;
use Closure;
use PHPUnit\Framework\Attributes\DataProvider;
use PHPUnit\Framework\TestCase;
use Tests\Support\PayFixtures;

final class PayDataTest extends TestCase
{
    public function test_every_fixture_decodes_into_its_dto(): void
    {
        $catalog = PayCatalog::from(Reader::pay(PayFixtures::catalog(), 'catalog'));
        $this->assertSame(1, $catalog->priceVersion);
        $this->assertSame(['tron'], array_map(static fn ($network): string => $network->code, $catalog->offeredNetworks()));
        $this->assertNotNull($catalog->asset('tron', 'USDT'));
        $this->assertNull($catalog->asset('bitcoin', 'BTC'));
        $this->assertSame(300, $catalog->account?->creditCents);

        $order = PayOrder::from(Reader::pay(PayFixtures::order(['invoices' => [PayFixtures::invoice(['transfers' => [PayFixtures::transfer()]])]]), 'order'));
        $this->assertSame('22.000213', $order->latestInvoice()?->amountText);
        $this->assertSame('22000213', $order->invoices[0]->transfers[0]->amount);
        $this->assertFalse($order->isFinal());
        $paidTon = PayInvoice::from(Reader::pay(PayFixtures::invoice(['network' => 'ton', 'asset' => 'TON', 'decimals' => 9, 'address' => 'UQ'.str_repeat('A', 46),
            'amount' => '1000', 'amount_text' => '0.000001', 'ton_comment' => 'dx7kq2m9xd4hpazr1c', 'state' => 'paid', 'seconds_left' => 0]), 'invoice'));
        $this->assertNull($paidTon->paymentUri);
        $this->assertFalse($paidTon->isLive());
        $stars = PayOrder::from(Reader::pay(PayFixtures::starsOrder(), 'order'));
        $this->assertSame('https://t.me/$AbCdEfGhIjKl', $stars->stars?->link);
        $fulfilled = PayOrder::from(Reader::pay(PayFixtures::starsOrder(['state' => 'fulfilled', 'funded' => 2500, 'due' => 0, 'seconds_left' => 0,
            'settled_at' => '2026-11-03T09:20:00Z', 'stars' => ['stars' => 2500, 'link' => null, 'link_state' => 'ready'],
            'actions' => ['cancel' => false, 'remainder' => false, 'claim' => false, 'stars_link' => false]]), 'order'));
        $this->assertNull($fulfilled->stars?->link);

        $account = PayAccount::from(Reader::pay(PayFixtures::account(), 'account'));
        $this->assertSame('rich', $account->displayRank());
        $this->assertNull($account->grants[0]->revokedAt);
        $this->assertSame('fulfilled', PayOrderSummary::from(Reader::pay(PayFixtures::orderSummary(), 'order'))->state);
        $this->assertSame(300, PayCreditEntry::from(Reader::pay(PayFixtures::creditEntry(), 'credit'))->amountCents);

        $review = PayReviewItem::from(Reader::pay(PayFixtures::reviewItem(), 'review'));
        $this->assertTrue($review->isLive());
        $this->assertSame(2140, $review->transfer?->valueCents);
        $this->assertSame(PayFixtures::USER_ID, $review->order?->userId);
        $this->assertSame(2500, PayStarsPayment::from(Reader::pay(PayFixtures::starsPayment(), 'stars'))->stars);
        $this->assertCount(2, PayLedgerTxn::from(Reader::pay(PayFixtures::ledgerTxn(), 'ledger'))->entries);
        $this->assertNull(PayPriceSet::from(Reader::pay(PayFixtures::priceSet(), 'price'))->createdBy);
        $current = PayPriceSet::from(Reader::pay(PayFixtures::priceSet(), 'price'));
        $preview = PayPricePreview::from(Reader::pay(PayFixtures::preview(), 'preview'), $current, 120, 'typed');
        $this->assertSame('typed', $preview->reason);
        $this->assertSame([100, 120, 2300, []], [$preview->oldStarsPerUsd, $preview->newStarsPerUsd, $preview->marginBps, $preview->warnings]);
        $lowered = PayPricePreview::from(Reader::pay(PayFixtures::preview(['stars_margin_bps' => 900, 'products' => [
            ['code' => 'rich', 'usd_cents_old' => 1000, 'usd_cents_new' => 900, 'stars_old' => 1000, 'stars_new' => 900],
            ['code' => 'elite', 'usd_cents_old' => 2500, 'usd_cents_new' => 3000, 'stars_old' => 2500, 'stars_new' => 3000],
            ['code' => 'upgrade', 'usd_cents_old' => 1500, 'usd_cents_new' => 2100, 'stars_old' => 1500, 'stars_new' => 2100],
        ]]), 'preview'), $current, 100, 'r');
        $this->assertSame(['price_lowered', 'stars_margin_thin'], $lowered->warnings);
        $overview = PayOverview::from(Reader::pay(PayFixtures::overview(), 'overview'));
        $this->assertSame(1000, $overview->revenue['7d']['stars']);
        $this->assertSame('ok', $overview->invariants->state);
        $this->assertSame(3, $overview->openOrders);
        $this->assertNotNull($overview->reviewOldestAt);
        $this->assertSame('unknown', PayOverview::from(Reader::pay(PayFixtures::overview(['invariants' => null]), 'overview'))->invariants->state);
        $failed = PayOverview::from(Reader::pay(PayFixtures::overview(['invariants' => PayFixtures::invariants(false, 2, true)]), 'overview'))->invariants;
        $this->assertSame(['failed', 2, false], [$failed->state, $failed->violations, $failed->acknowledged]);
        $health = PayHealth::from(Reader::pay(PayFixtures::health(), 'health'), $overview->invariants);
        $this->assertSame(['pending' => 1, 'dead' => 0], $health->outbox['tgbot']);
        $this->assertSame('down', $health->watchers[0]->endpoints[1]->state);
        $this->assertSame(50, $health->networks[1]->xpub?->gapLimit);
        $this->assertSame('ok', $health->networks[0]->address?->integrity);
        $failover = PayHealth::from(Reader::pay(self::healthWithEndpoints([
            ['name' => 'a:1', 'state' => 'ok', 'last_error' => null], ['name' => 'a:2', 'state' => 'benched', 'last_error' => 'rate_limited'], ['name' => 'b', 'state' => 'ok', 'last_error' => null],
        ]), 'health'), $overview->invariants);
        $this->assertSame(['a:1', 'a:2', 'b'], array_map(static fn ($endpoint): string => $endpoint->name, $failover->watchers[0]->endpoints));
        $orders = PayOrderSummary::from(Reader::pay(PayFixtures::orderSummary(['user_id' => PayFixtures::USER_ID]), 'order'), true);
        $this->assertSame(PayFixtures::USER_ID, $orders->userId);
        $transfer = PayAdminTransfer::from(Reader::pay(PayFixtures::adminTransfer(), 'transfer'));
        $this->assertNull($transfer->invoiceSeq);
        $this->assertSame(6, $transfer->decimals);
        $this->assertSame(1, PayAdminTransfer::from(Reader::pay(PayFixtures::adminTransfer(['invoice_seq' => 1]), 'transfer'))->invoiceSeq);

        $link = TgLink::from(Reader::tg(PayFixtures::link(), 'link'));
        $this->assertSame('alice_tg', $link->username);
        $this->assertFalse(TgLink::from(Reader::tg(PayFixtures::unlinked(), 'link'))->linked);
        $this->assertTrue(TgStatus::from(Reader::tg(PayFixtures::tgStatus(), 'status'))->announce->enabled);
        $this->assertSame('live', TgAnnouncement::from(Reader::tg(PayFixtures::announcement(), 'a'), 'doxlandnet')->state);
        $this->assertSame(1, ServiceAuditEntry::from(Reader::pay(PayFixtures::auditEntry(1, str_repeat('0', 64)), 'audit'), ServiceAuditEntry::PAY_ACTORS, ServiceAuditEntry::PAY_TARGETS)->seq);
        $token = TgLinkToken::from(Reader::tg(['deep_link' => 'https://t.me/DoxlandNet_Bot?start=lk_'.str_repeat('A', 43), 'expires_at' => '2026-11-03T09:10:00Z', 'seconds_left' => 600], 'token'), 'doxlandnet_bot');
        $this->assertSame(600, $token->secondsLeft);
    }

    /** @return iterable<string, array{Closure(): mixed}> */
    public static function malformed(): iterable
    {
        $order = self::orderParser(...);
        $invoice = self::invoiceParser(...);
        yield 'unknown order state' => [$order(['state' => 'paid'])];
        yield 'missing member' => [static fn (): PayOrder => PayOrder::from(Reader::pay(array_diff_key(PayFixtures::order(), ['actions' => 1]), 'order'))];
        yield 'product and rank disagree' => [$order(['product' => 'upgrade'])];
        yield 'stars without currency' => [$order(['method' => 'stars'])];
        yield 'credit above price' => [$order(['credit_applied_cents' => 2600])];
        yield 'settled open order' => [$order(['settled_at' => '2026-11-03T09:10:00Z'])];
        yield 'float price' => [$order(['price' => 25.0])];
        yield 'bot crypto order' => [$order(['origin' => 'bot'])];
        yield 'invoice sequence gap' => [$order(['invoices' => [PayFixtures::invoice(['seq' => 2])]])];
        yield 'bad reference' => [$order(['ref' => '7KQ2M9XD4HPAZR1C'])];
        yield 'amount text disagrees' => [$invoice(['amount_text' => '22.000214'])];
        yield 'trailing zero amount text' => [$invoice(['amount' => '22000000', 'amount_text' => '22.000000'])];
        yield 'float amount' => [$invoice(['amount' => 22.000213])];
        yield 'negative amount' => [$invoice(['amount' => '-1'])];
        yield 'wrong decimals' => [$invoice(['decimals' => 18])];
        yield 'pair not in registry' => [$invoice(['asset' => 'USDC'])];
        yield 'evm address on tron' => [$invoice(['address' => '0x'.str_repeat('ab', 20)])];
        yield 'tron with a payment uri' => [$invoice(['payment_uri' => 'tron:'.PayFixtures::TRON_ADDRESS])];
        yield 'ton without comment' => [$invoice(['network' => 'ton', 'asset' => 'TON', 'decimals' => 9, 'address' => 'UQ'.str_repeat('A', 46), 'amount' => '1000', 'amount_text' => '0.000001'])];
        yield 'uri for another address' => [$invoice(['network' => 'bitcoin', 'asset' => 'BTC', 'decimals' => 8, 'address' => 'bc1q'.str_repeat('q', 38), 'amount' => '1000', 'amount_text' => '0.00001',
            'payment_uri' => 'bitcoin:bc1q'.str_repeat('p', 38).'?amount=0.00001'])];
        yield 'live bitcoin invoice without uri' => [$invoice(['network' => 'bitcoin', 'asset' => 'BTC', 'decimals' => 8, 'address' => 'bc1q'.str_repeat('q', 38), 'amount' => '1000', 'amount_text' => '0.00001'])];
        yield 'paid invoice still offering a uri' => [$invoice(['network' => 'bitcoin', 'asset' => 'BTC', 'decimals' => 8, 'address' => 'bc1q'.str_repeat('q', 38), 'amount' => '1000', 'amount_text' => '0.00001',
            'state' => 'paid', 'seconds_left' => 0, 'payment_uri' => 'bitcoin:bc1q'.str_repeat('q', 38).'?amount=0.00001'])];
        yield 'uri with spaces' => [$invoice(['network' => 'bitcoin', 'asset' => 'BTC', 'decimals' => 8, 'address' => 'bc1q'.str_repeat('q', 38), 'amount' => '1000', 'amount_text' => '0.00001',
            'payment_uri' => 'bitcoin:bc1q'.str_repeat('q', 38).'?amount=0.00001 javascript:x'])];
        yield 'endpoint outside both lists' => [static fn (): PayHealth => PayHealth::from(Reader::pay(self::healthWithEndpoints([['name' => 'c', 'state' => 'ok', 'last_error' => null]]), 'health'),
            PayInvariants::from(null))];
        yield 'endpoint state outside the list' => [static fn (): PayHealth => PayHealth::from(Reader::pay(self::healthWithEndpoints([['name' => 'a', 'state' => 'error', 'last_error' => null]]), 'health'),
            PayInvariants::from(null))];
        yield 'admin order summary without its user' => [static fn (): PayOrderSummary => PayOrderSummary::from(Reader::pay(PayFixtures::orderSummary(), 'order'), true)];
        yield 'audit entry with a list in its details' => [static fn (): ServiceAuditEntry => ServiceAuditEntry::from(Reader::pay(PayFixtures::auditEntry(2, str_repeat('0', 64), ['details' => ['ledger' => [35]]]), 'audit'), ServiceAuditEntry::PAY_ACTORS, ServiceAuditEntry::PAY_TARGETS)];
        yield 'stars link elsewhere' => [static fn (): PayOrder => PayOrder::from(Reader::pay(PayFixtures::starsOrder(['stars' => ['stars' => 2500, 'link' => 'https://evil.example/$x', 'link_state' => 'ready']]), 'order'))];
        yield 'stars link without ready' => [static fn (): PayOrder => PayOrder::from(Reader::pay(PayFixtures::starsOrder(['stars' => ['stars' => 2500, 'link' => null, 'link_state' => 'ready']]), 'order'))];
        yield 'closed stars order still offering its link' => [static fn (): PayOrder => PayOrder::from(Reader::pay(PayFixtures::starsOrder(['state' => 'fulfilled', 'funded' => 2500, 'due' => 0,
            'seconds_left' => 0, 'settled_at' => '2026-11-03T09:20:00Z', 'actions' => ['cancel' => false, 'remainder' => false, 'claim' => false, 'stars_link' => false]]), 'order'))];
        yield 'stars amount differs from price' => [static fn (): PayOrder => PayOrder::from(Reader::pay(PayFixtures::starsOrder(['stars' => ['stars' => 2400, 'link' => null, 'link_state' => 'failed']]), 'order'))];
        yield 'admin grant with order' => [static fn (): PayAccount => PayAccount::from(Reader::pay(PayFixtures::account(['grants' => [['id' => PayFixtures::UUID_A, 'rank' => 'rich', 'kind' => 'admin',
            'order_ref' => PayFixtures::REF, 'granted_at' => '2026-11-03T09:10:00Z', 'revoked_at' => null, 'revoke_kind' => null]]]), 'account'))];
        yield 'zero credit entry' => [static fn (): PayCreditEntry => PayCreditEntry::from(Reader::pay(PayFixtures::creditEntry(['amount_cents' => 0]), 'credit'))];
        yield 'unbalanced ledger' => [static fn (): PayLedgerTxn => PayLedgerTxn::from(Reader::pay(PayFixtures::ledgerTxn(['entries' => [['account' => 'revenue:usd:elite', 'currency' => 'USD', 'amount' => -1], ['account' => 'order:x', 'currency' => 'USD', 'amount' => 2]]]), 'ledger'))];
        yield 'review action not allowed for kind' => [static fn (): PayReviewItem => PayReviewItem::from(Reader::pay(PayFixtures::reviewItem(['allowed' => ['credit_order']]), 'review'))];
        yield 'resolved item still offering actions' => [static fn (): PayReviewItem => PayReviewItem::from(Reader::pay(PayFixtures::reviewItem(['state' => 'resolved', 'resolution' => 'to_credit', 'resolved_at' => '2026-11-03T10:00:00Z']), 'review'))];
        yield 'elite not above rich' => [static fn (): PayPriceSet => PayPriceSet::from(Reader::pay(PayFixtures::priceSet(['elite_usd_cents' => 1050]), 'price'))];
        yield 'invariants failed without violations' => [static fn (): PayOverview => PayOverview::from(Reader::pay(PayFixtures::overview(['invariants' => PayFixtures::invariants(false, 0)]), 'overview'))];
        yield 'review age without open items' => [static fn (): PayOverview => PayOverview::from(Reader::pay(PayFixtures::overview(['review' => ['open' => 0, 'oldest_seconds' => 10, 'by_kind' => []]]), 'overview'))];
        yield 'preview for another price version' => [static fn (): PayPricePreview => PayPricePreview::from(Reader::pay(PayFixtures::preview(['current_version' => 2]), 'preview'), PayPriceSet::from(Reader::pay(PayFixtures::priceSet(), 'price')), 100, 'r')];
        yield 'xpub on an account chain' => [static fn (): PayAdminNetwork => PayAdminNetwork::from(Reader::pay(PayFixtures::network(['xpub' => ['fingerprint' => 'WXYZ-0123-4567-89AB', 'state' => 'active', 'next_index' => 1, 'gap_limit' => 50, 'gap_used' => 1, 'integrity' => 'ok']]), 'network'))];
        yield 'matched transfer without order' => [static fn (): PayAdminTransfer => PayAdminTransfer::from(Reader::pay(PayFixtures::adminTransfer(['order_ref' => null]), 'transfer'))];
        yield 'unlinked with handle' => [static fn (): TgLink => TgLink::from(Reader::tg(array_merge(PayFixtures::unlinked(), ['username' => 'mallory']), 'link'))];
        yield 'hidden yet shown' => [static fn (): TgLink => TgLink::from(Reader::tg(PayFixtures::link(['hidden' => true]), 'link'))];
        yield 'deep link for another bot' => [static fn (): TgLinkToken => TgLinkToken::from(Reader::tg(['deep_link' => 'https://t.me/evil_bot?start=lk_'.str_repeat('A', 43), 'expires_at' => '2026-11-03T09:10:00Z', 'seconds_left' => 600], 'token'), 'doxlandnet_bot')];
        yield 'message in another channel' => [static fn (): TgAnnouncement => TgAnnouncement::from(Reader::tg(PayFixtures::announcement(['message_url' => 'https://t.me/evilchannel/1']), 'a'), 'doxlandnet')];
        yield 'unknown announcement reason' => [static fn (): TgAnnouncement => TgAnnouncement::from(Reader::tg(PayFixtures::announcement(['reason' => 'paid_boost']), 'a'), 'doxlandnet')];
        yield 'audit details with markup control' => [static fn (): ServiceAuditEntry => ServiceAuditEntry::from(Reader::pay(PayFixtures::auditEntry(1, str_repeat('0', 64), ['details' => ['x' => "a\u{202E}b"]]), 'audit'), ServiceAuditEntry::PAY_ACTORS, ServiceAuditEntry::PAY_TARGETS)];
        yield 'time with an offset' => [$order(['created_at' => '2026-11-03T09:00:00+01:00'])];
        yield 'impossible date' => [$order(['created_at' => '2026-02-30T09:00:00Z'])];
    }

    /**
     * @param  array<string, mixed>  $overrides
     * @return Closure(): PayOrder
     */
    private static function orderParser(array $overrides): Closure
    {
        return static fn (): PayOrder => PayOrder::from(Reader::pay(PayFixtures::order($overrides), 'order'));
    }

    /**
     * @param  list<array<string, mixed>>  $endpoints
     * @return array<string, mixed>
     */
    private static function healthWithEndpoints(array $endpoints): array
    {
        return array_replace(PayFixtures::health(), ['watchers' => [[
            'network' => 'tron', 'state' => 'ok', 'head' => 66012345, 'finalized' => 66012326, 'lag' => 0, 'last_ok_at' => '2026-11-03T09:14:05Z',
            'last_error' => null, 'endpoints' => $endpoints,
        ]]]);
    }

    /**
     * @param  array<string, mixed>  $overrides
     * @return Closure(): PayInvoice
     */
    private static function invoiceParser(array $overrides): Closure
    {
        return static fn (): PayInvoice => PayInvoice::from(Reader::pay(PayFixtures::invoice($overrides), 'invoice'));
    }

    /** @param Closure(): mixed $parse */
    #[DataProvider('malformed')]
    public function test_malformed_objects_fail_closed(Closure $parse): void
    {
        try {
            $parse();
            $this->fail('accepted a malformed object');
        } catch (PayUnavailable|TgUnavailable $exception) {
            $this->assertSame('malformed', $exception->reason);
            $this->assertSame(30, $exception->retryAfter);
        }
    }

    public function test_go_times_with_nanoseconds_are_truncated_to_microseconds(): void
    {
        $order = PayOrder::from(Reader::pay(PayFixtures::order(['created_at' => '2026-11-03T09:00:00.123456789Z']), 'order'));
        $this->assertSame('2026-11-03T09:00:00.123456', $order->createdAt->format('Y-m-d\TH:i:s.u'));
    }

    public function test_decimal_text_and_atomic_units_round_trip_exactly(): void
    {
        $this->assertSame('22.000213', Chains::decimalText('22000213', 6));
        $this->assertSame('0.000001', Chains::decimalText('1', 6));
        $this->assertSame('22', Chains::decimalText('22000000', 6));
        $this->assertSame('0', Chains::decimalText('0', 18));
        $this->assertSame('123456789012345678901234567890.123456789012345678', Chains::decimalText('123456789012345678901234567890123456789012345678', 18));
        foreach (['22000213' => 6, '1' => 18, '100000000' => 8, '999999999999999999999999999999' => 18] as $atomic => $decimals) {
            $this->assertSame((string) $atomic, Chains::atomic(Chains::decimalText((string) $atomic, $decimals), $decimals));
        }
        $this->assertSame('21400213', Chains::atomic('21.400213', 6));
        $this->assertSame('21400000', Chains::atomic('21.4', 6));
        foreach (['', '0', '0.000000', '-1', '1e6', '1.0000001', '01.5', ' ', '1,5', '1.', '.5', '0x10'] as $bad) {
            $this->assertNull(Chains::atomic($bad, 6), $bad);
        }
    }

    public function test_claimed_transaction_ids_are_normalised_per_network(): void
    {
        $hex = str_repeat('AB', 32);
        $this->assertSame('0x'.mb_strtolower($hex), Chains::normaliseTxid('ethereum', '0x'.$hex));
        $this->assertSame(mb_strtolower($hex), Chains::normaliseTxid('tron', ' '.$hex.' '));
        $this->assertSame(mb_strtolower($hex), Chains::normaliseTxid('bitcoin', $hex));
        $this->assertNull(Chains::normaliseTxid('bitcoin', '0x'.$hex));
        $this->assertNull(Chains::normaliseTxid('ethereum', $hex));
        $this->assertSame(str_repeat('a', 43).'=', Chains::normaliseTxid('ton', str_repeat('a', 43).'='));
        $this->assertSame(str_repeat('-', 43).'=', Chains::normaliseTxid('ton', str_repeat('+', 43).'='));
        $this->assertSame(str_repeat('1', 64), Chains::normaliseTxid('solana', str_repeat('1', 64)));
        $this->assertNull(Chains::normaliseTxid('solana', str_repeat('1', 65)));
        $this->assertNull(Chains::normaliseTxid('solana', str_repeat('1', 32)));
        $this->assertNull(Chains::normaliseTxid('solana', str_repeat('0', 88)));
        $this->assertSame(32, Chains::base58Length('11111111111111111111111111111111'));
    }
}

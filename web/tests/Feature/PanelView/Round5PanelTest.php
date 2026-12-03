<?php

declare(strict_types=1);

namespace Tests\Feature\PanelView;

use App\Auth\TwoFactorState;
use App\Core\Data\PasteMeta;
use App\Core\Data\Restriction;
use App\Models\User;
use App\Pay\Data\PayAccount;
use App\Pay\Data\PayAdminTransfer;
use App\Pay\Data\PayHealth;
use App\Pay\Data\PayInvariants;
use App\Pay\Data\PayLedgerTxn;
use App\Pay\Data\PayOrder;
use App\Pay\Data\PayOverview;
use App\Pay\Data\PayPricePreview;
use App\Pay\Data\PayPriceSet;
use App\Pay\Data\PayRankRow;
use App\Pay\Data\PayReviewItem;
use App\Pay\Data\PayStarsPayment;
use App\Support\Internal\Reader;
use App\Support\Internal\ServiceAuditEntry;
use App\Telegram\Data\TgAnnouncement;
use App\Telegram\Data\TgLink;
use App\Telegram\Data\TgStatus;
use App\View\Text;
use Carbon\CarbonImmutable;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\MessageBag;
use Illuminate\Support\ViewErrorBag;
use Tests\TestCase;

final class Round5PanelTest extends TestCase
{
    private const REF = '7kq2m9xd4hpazr1c';

    private const USER = '0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b';

    private const ITEM = '0199a2c1-1c3d-7e5f-8a9b-0c1d2e3f4a5b';

    private const TRANSFER = '0199a2d1-1c3d-7e5f-8a9b-0c1d2e3f4a5b';

    private const TRON = 'TQrY8tryqsYVCYS3MFbtffiPp2ccyn4STm';

    private const TON = 'UQAbCdEfGhIjKlMnOpQrStUvWxYz0123456789_-AbCdEfGh';

    private const TXID = '9f3c0d1e2f3a4b5c6d7e8f9a0b1c2d3e4f5a6b7c8d9e0f1a2b3c4d5e6f7a8b9c';

    private const HOSTILE = '<img src=x onerror=alert(1)>"&\'';

    protected function setUp(): void
    {
        parent::setUp();
        $this->withoutVite();
        Http::fake(['*' => Http::response(['error' => ['code' => 'unavailable']], 503)]);
        $this->app->setLocale('en');
        $this->app['request']->setLaravelSession($this->app['session.store']);
    }

    public function test_the_overview_counts_queues_and_revenue_and_warns_about_a_failed_check(): void
    {
        $html = $this->render('admin.payments.overview', ['overview' => self::overview()]);
        $this->assertStringContainsString('crypto: on · stars: off', $html);
        $this->assertStringContainsString('[!] a ledger check failed.', $html);
        $this->assertMatchesRegularExpression('#<td data-label="period"><span class="v">today</span></td>\s*<td class="num nowrap" data-label="crypto"><span class="v"><bdi>\$22.00</bdi></span></td>\s*<td class="num nowrap" data-label="credit"><span class="v"><bdi>\$0.00</bdi></span></td>\s*<td class="num nowrap" data-label="stars"><span class="v"><bdi>2,500 stars</bdi></span></td>#', $html);
        $this->assertStringContainsString('<a href="http://127.0.0.1/admin/payments/orders/status/underpaid">1</a>', $html);
        $this->assertStringContainsString('<a href="http://127.0.0.1/admin/payments/review" class="tag-danger">2</a>', $html);
        $this->assertStringContainsString('[&nbsp;1 dead&nbsp;]', $html);
        $this->assertStringContainsString('[&nbsp;3 violations&nbsp;]', $html);
        $this->assertStringContainsString('aria-current="page" >[&nbsp;overview&nbsp;]', $html);
        $this->assertMatchesRegularExpression('#<summary aria-haspopup="true" class="current"><span\s*>\[&nbsp;payments&nbsp;<span class="caret" aria-hidden="true">v</span>&nbsp;\]</span></summary>#', $html);
        $this->assertStringContainsString('payments <span class="count">(2)</span>', $html);
        $this->assertNoQueryStrings($html);
    }

    public function test_the_health_page_shows_watchers_oracle_integrity_and_the_bot(): void
    {
        $html = $this->render('admin.payments.health', ['health' => self::health(), 'bot' => self::bot()]);
        $this->assertMatchesRegularExpression('#<span class="v">TRON</span></td>\s*<td class="nowrap" data-label="state"><span class="v"><span class="tag-danger">\[&nbsp;degraded&nbsp;\]</span></span></td>\s*<td class="num" data-label="head"><span class="v" dir="ltr">66012345</span></td>#', $html);
        $this->assertStringContainsString('<code>b</code> <span class="tag-danger">down</span> <span class="meta">(<code>timeout</code>)</span>', $html);
        $this->assertStringContainsString('<span class="v" dir="ltr">$100012.34</span>', $html);
        $this->assertStringContainsString('3 of 4 accepted:', $html);
        $this->assertStringContainsString('<span class="nowrap tag-danger"><code>kraken</code> 900 s ago</span>', $html);
        $this->assertStringContainsString('<span class="v" dir="ltr">1.00 %</span>', $html);
        $this->assertStringContainsString('[&nbsp;pin mismatch&nbsp;]', $html);
        $this->assertStringContainsString('gap <bdi class="nowrap" dir="ltr">3 / 50</bdi>', $html);
        $this->assertStringContainsString('payments 0 · chats 2 · background 1', $html);
        $this->assertStringContainsString('[&nbsp;missing rights&nbsp;]', $html);
        $this->assertStringContainsString('announcements: on · stars: off', $html);
        $this->assertStringContainsString('to telegram: 2 waiting · <span class="tag-danger">[&nbsp;1 dead&nbsp;]</span>', $html);
        $this->assertStringContainsString('<form method="post" action="http://127.0.0.1/admin/payments/ledger/verify" class="pform">', $html);
        $down = $this->render('admin.payments.health', ['health' => self::health(), 'bot' => null]);
        $this->assertStringContainsString('[&nbsp;unreachable&nbsp;]', $down);
    }

    public function test_the_order_list_filters_by_state_and_names_users(): void
    {
        $html = $this->render('admin.payments.orders', [
            'items' => [self::order([], true)],
            'state' => 'open',
            'next' => 'http://127.0.0.1/admin/payments/orders/status/open/after/'.str_repeat('C', 32),
            'usernames' => [self::USER => 'zoe_writes'],
        ]);
        $this->assertStringContainsString('aria-current="page" >[&nbsp;open&nbsp;]', $html);
        $this->assertStringContainsString('<span class="nm-wrap"><a class="nm" href="http://127.0.0.1/admin/users/zoe_writes"><bdi>zoe_writes</bdi></a>', $html);
        $this->assertStringContainsString('<a href="http://127.0.0.1/admin/payments/orders/'.self::REF.'"><code>7kq2-m9xd-4hpa-zr1c</code></a>', $html);
        $this->assertStringContainsString('<bdi>$25.00</bdi>', $html);
        $this->assertStringContainsString('rel="next">[&nbsp;'.e(Text::get('common.lists.next')).'&nbsp;]</a>', $html);
        $unknown = $this->render('admin.payments.orders', ['items' => [self::order([], true)], 'state' => null, 'next' => null, 'usernames' => []]);
        $this->assertStringContainsString('<code title="'.self::USER.'">0199a2b4…</code>', $unknown);
    }

    public function test_the_order_detail_shows_its_money_trail_and_guards_the_refund(): void
    {
        $order = PayOrder::detail(Reader::pay([
            'order' => self::orderJson(['state' => 'fulfilled', 'settled_at' => '2026-11-03T09:20:00Z', 'funded' => 2200, 'due' => 0, 'seconds_left' => 0,
                'invoices' => [self::invoiceJson(['state' => 'paid'])]], true),
            'claims' => [['id' => self::ITEM, 'network' => 'tron', 'txid' => self::TXID, 'outcome' => 'matched', 'created_at' => '2026-11-03T09:02:00Z']],
            'review' => [],
            'ledger' => [self::ledgerJson()],
            'grants' => [['id' => self::ITEM, 'rank' => 'elite', 'kind' => 'purchase', 'order_ref' => self::REF, 'granted_at' => '2026-11-03T09:20:00Z', 'revoked_at' => null, 'revoke_kind' => null]],
            'audit' => [self::auditJson(['reason' => self::HOSTILE])],
        ], 'detail'));
        $html = $this->render('admin.payments.order', ['order' => $order, 'forms' => ['refund' => true], 'usernames' => [self::USER => 'zoe_writes']]);
        $this->assertStringContainsString('(none → elite)', $html);
        $this->assertStringContainsString('<code class="wrap-any">'.self::TRON.'</code>', $html);
        $this->assertStringContainsString('<span class="v" dir="ltr"><code>22.000213</code> USDT</span>', $html);
        $this->assertStringContainsString('<bdi>$22.00</bdi>', $html);
        $this->assertStringContainsString('<span class="v">matched</span>', $html);
        $this->assertStringContainsString('<code>payment.crypto</code> <span class="meta">crypto payment</span>', $html);
        $this->assertStringContainsString('<span class="nowrap">dr</span> <code class="wrap-any">receipts:tron:USDT</code>', $html);
        $this->assertStringContainsString('&lt;img src=x onerror=alert(1)&gt;&quot;&amp;&#039;', $html);
        $this->assertStringNotContainsString('<img src=x', $html);
        $form = $this->form($html, '/admin/payments/orders/'.self::REF.'/refund');
        foreach (['name="network"\s+required', 'name="asset"\s+required', 'name="amount"\s+required', 'name="txid"\s+required', 'name="reason" required maxlength="500"', 'name="confirm" value="1" required', 'name="code" required maxlength="32" inputmode="numeric" autocomplete="one-time-code"'] as $field) {
            $this->assertMatchesRegularExpression('#'.$field.'#', $form);
        }
        $none = $this->render('admin.payments.order', ['order' => $order, 'forms' => ['refund' => false], 'usernames' => []]);
        $this->assertStringNotContainsString('/refund"', $none);
    }

    public function test_a_review_item_offers_exactly_its_allowed_resolutions_with_their_effect(): void
    {
        $item = self::review();
        $html = $this->render('admin.payments.review-item', ['item' => $item, 'usernames' => [self::USER => 'zoe_writes']]);
        $form = $this->form($html, '/admin/payments/review/'.self::ITEM.'/resolve');
        $this->assertStringStartsWith('<button type="submit" class="sr-only" disabled tabindex="-1" aria-hidden="true"></button>', $this->firstControl($form));
        preg_match_all('#name="action" value="([a-z_]+)"#', $form, $actions);
        $this->assertSame(['accept_shortfall', 'to_credit', 'refunded'], $actions[1]);
        $this->assertStringContainsString('$0.60 is written off and the rank is given', $form);
        $this->assertStringContainsString('$21.40 goes to the named user&#039;s credit', $form);
        $this->assertStringContainsString('name="username" maxlength="24" pattern="[a-z0-9_]{3,24}"', $form);
        $this->assertStringContainsString('value="zoe_writes"', $form);
        $this->assertStringContainsString('name="refund_network" ', $form);
        $this->assertStringContainsString('<option value="tron" selected>TRON</option>', $form);
        $this->assertStringNotContainsString('name="refund_txid" required', $form);
        $this->assertStringNotContainsString('name="order_ref"', $form);
        $this->assertStringNotContainsString('name="value_usd"', $form);
        $this->assertStringContainsString('name="code" required', $form);
        $this->assertStringContainsString('&lt;img src=x onerror=alert(1)&gt;', $html);
        $this->assertStringNotContainsString('<img src=x', $html);
        $resolved = $this->render('admin.payments.review-item', ['item' => self::review(['state' => 'resolved', 'allowed' => [], 'resolution' => 'to_credit', 'resolved_at' => '2026-11-03T10:00:00Z', 'resolved_by' => self::USER, 'resolution_reason' => self::HOSTILE]), 'usernames' => []]);
        $this->assertStringNotContainsString('/resolve"', $resolved);
        $this->assertStringContainsString('turn into credit', $resolved);
        $this->assertStringContainsString('<bdi class="pre-wrap">&lt;img src=x onerror=alert(1)&gt;&quot;&amp;&#039;</bdi>', $resolved);
    }

    public function test_review_items_with_suggestions_take_an_order_reference(): void
    {
        $item = self::review(['kind' => 'late', 'allowed' => ['credit_order', 'to_credit', 'refunded', 'ignored'], 'suggestions' => [
            ['order_ref' => self::REF, 'user_id' => self::USER, 'state' => 'expired', 'due_cents' => 2200, 'value_cents' => 2140, 'match' => 'amount'],
        ]]);
        $html = $this->render('admin.payments.review-item', ['item' => $item, 'usernames' => []]);
        $this->assertStringContainsString('<datalist id="resolve-order-refs">', $html);
        $this->assertStringContainsString('value="'.self::REF.'"', $html);
        $this->assertStringContainsString('pattern="[0-9a-hjkmnp-tv-zA-HJKMNP-TV-Z\-]{16,19}"', $html);
        $this->assertStringContainsString('<span class="v"><bdi>$21.40</bdi></span>', $html);
        $this->assertStringContainsString('records nothing; the coins stay unattributed', $html);
    }

    public function test_stars_payments_offer_a_refund_or_its_retry(): void
    {
        $payment = PayStarsPayment::from(Reader::pay([
            'id' => self::ITEM, 'charge_id' => 'stxAbC123_-.:x', 'order_ref' => self::REF, 'user_id' => self::USER, 'payer_tg_id' => 123456789, 'stars' => 2500,
            'state' => 'credited', 'received_at' => '2026-11-03T09:00:00Z',
            'refund' => ['kind' => 'admin', 'state' => 'failed', 'reason' => self::HOSTILE, 'requested_by' => self::USER, 'last_error' => 'tg_charge_not_found', 'done_at' => null],
        ], 'stars'));
        $html = $this->render('admin.payments.stars-payment', ['payment' => $payment, 'forms' => ['refund' => true], 'usernames' => []]);
        $this->assertStringContainsString('<code>123456789</code>', $html);
        $this->assertStringContainsString('<span class="tag-danger">failed</span>', $html);
        $this->assertStringContainsString('(<code>tg_charge_not_found</code>)', $html);
        $this->assertStringContainsString('&lt;img src=x onerror=alert(1)&gt;', $html);
        $form = $this->form($html, '/admin/payments/stars/'.self::ITEM.'/refund');
        $this->assertStringContainsString('[&nbsp;try the refund again&nbsp;]', $form);
        $this->assertStringContainsString('name="code" required', $form);
        $list = $this->render('admin.payments.stars', ['items' => [$payment], 'state' => null, 'next' => null, 'usernames' => [self::USER => 'zoe_writes']]);
        $this->assertStringContainsString('[&nbsp;refund failed&nbsp;]', $list);
    }

    public function test_the_ledger_and_transfers_list_their_rows(): void
    {
        $ledger = $this->render('admin.payments.ledger', ['items' => [PayLedgerTxn::from(Reader::pay(self::ledgerJson(), 'ledger'))], 'next' => null]);
        $this->assertStringContainsString('<span class="nowrap">cr</span> <code class="wrap-any">order:0199a2b4</code> <bdi class="nowrap">$22.00</bdi>', $ledger);
        $transfer = PayAdminTransfer::from(Reader::pay(self::transferJson(), 'transfer'));
        $list = $this->render('admin.payments.transfers', ['items' => [$transfer], 'state' => 'seen', 'next' => null, 'usernames' => []]);
        $this->assertStringContainsString('<a href="http://127.0.0.1/admin/payments/transfers/'.self::TRANSFER.'"><code class="wrap-any">'.self::TXID.'</code></a>', $list);
        $this->assertStringContainsString('<span class="tag-danger">in review</span>', $list);
        $detail = $this->render('admin.payments.transfer', ['transfer' => PayAdminTransfer::detail(Reader::pay(['transfer' => ['network' => 'ton', 'asset' => 'TON', 'to_address' => self::TON, 'memo' => self::HOSTILE, 'txid' => self::TXID, 'amount' => '21400213', 'amount_text' => '0.021400213'] + self::transferJson(), 'review' => []], 'detail')), 'usernames' => []]);
        $this->assertStringContainsString('<code>21400213</code> atomic units', $detail);
        $this->assertStringContainsString('<code class="wrap-any">&lt;img src=x onerror=alert(1)&gt;&quot;&amp;&#039;</code>', $detail);
        $this->assertStringNotContainsString('<img src=x', $detail);
        $this->assertStringContainsString('not in a block yet', $detail);
    }

    public function test_prices_preview_before_an_audited_step_up_apply(): void
    {
        $current = PayPriceSet::from(Reader::pay(['version' => 1, 'rich_usd_cents' => 1000, 'elite_usd_cents' => 2500, 'stars_per_usd' => 100, 'created_at' => '2026-11-01T00:00:00Z', 'created_by' => null, 'reason' => self::HOSTILE], 'price'));
        $html = $this->render('admin.payments.prices', ['current' => $current, 'history' => [$current], 'usernames' => []]);
        $this->assertStringContainsString('value="10.00"', $html);
        $this->assertStringContainsString('value="25.00"', $html);
        $this->assertStringContainsString('value="100"', $html);
        $this->assertStringContainsString('<bdi>1,500 stars</bdi>', $html);
        $this->assertStringContainsString('&lt;img src=x onerror=alert(1)&gt;', $html);
        $this->assertStringContainsString('<form method="post" action="http://127.0.0.1/admin/payments/prices/preview" class="pform">', $html);
        $preview = PayPricePreview::from(Reader::pay([
            'current_version' => 1,
            'products' => [
                ['code' => 'rich', 'usd_cents_old' => 1000, 'usd_cents_new' => 900, 'stars_old' => 1000, 'stars_new' => 1080],
                ['code' => 'elite', 'usd_cents_old' => 2500, 'usd_cents_new' => 2500, 'stars_old' => 2500, 'stars_new' => 3000],
                ['code' => 'upgrade', 'usd_cents_old' => 1500, 'usd_cents_new' => 1600, 'stars_old' => 1500, 'stars_new' => 1920],
            ],
            'open_orders' => 2, 'stars_margin_bps' => 3500,
        ], 'preview'), $current, 120, self::HOSTILE);
        $token = str_repeat('T', 43);
        $page = $this->render('admin.payments.price-preview', ['preview' => $preview, 'token' => $token]);
        $this->assertStringContainsString('[*] a price goes down.', $page);
        $this->assertStringContainsString('100 → <strong>120</strong>', $page);
        $this->assertStringContainsString('35.00 %', $page);
        $this->assertStringContainsString('2 open orders keep their price', $page);
        $form = $this->form($page, '/admin/payments/prices/preview/'.$token.'/apply');
        $this->assertStringContainsString('name="confirm" value="1" required', $form);
        $this->assertStringContainsString('name="code" required', $form);
    }

    public function test_networks_are_read_only_and_rescan_one_enabled_watcher_per_form(): void
    {
        $networks = self::health()->networks;
        $html = $this->render('admin.payments.networks', ['networks' => $networks, 'errors' => (new ViewErrorBag)->put('default', new MessageBag(['code' => ['wrong code']]))]);
        $this->assertStringContainsString('<form method="post" action="http://127.0.0.1/admin/payments/watchers/tron/rescan" class="pform">', $html);
        $this->assertStringNotContainsString('/admin/payments/watchers/bitcoin/rescan', $html);
        $this->assertStringContainsString('<code title="TR7NHqjeKQxGTCi8q8ZY4pL8otSzgjLj6t">TR7NHq…gjLj6t</code>', $html);
        $this->assertStringContainsString('retired, still watched', $html);
        $this->assertSame(0, mb_substr_count($html, 'wrong code'));
        $this->assertStringContainsString('name="from" required maxlength="18" pattern="[0-9]{1,18}"', $html);
    }

    public function test_paid_ranks_and_the_channel_log_name_users_with_badges_and_escape_titles(): void
    {
        $ranks = $this->render('admin.ranks', [
            'items' => [PayRankRow::from(Reader::pay(['user_id' => self::USER, 'rank' => 'elite', 'version' => 4, 'changed_at' => '2026-11-03T09:00:00Z'], 'rank')),
                PayRankRow::from(Reader::pay(['user_id' => self::ITEM, 'rank' => 'rich', 'version' => 1, 'changed_at' => '2026-11-03T09:00:00Z'], 'rank'))],
            'rank' => null, 'next' => null, 'usernames' => [self::USER => 'zoe_writes'],
        ]);
        $this->assertStringContainsString('<span class="nm-wrap"><a class="nm" href="http://127.0.0.1/admin/users/zoe_writes"><bdi>zoe_writes</bdi></a>&nbsp;<span class="rank rank-elite"', $ranks);
        $this->assertStringContainsString('deleted account', $ranks);
        $announcement = TgAnnouncement::from(Reader::tg([
            'paste_id' => 'Ab3dE5gH9jK1', 'state' => 'retracted', 'reason' => 'flagged', 'author_user_id' => self::USER, 'counted_at' => '2026-11-03T09:02:00Z',
            'posted_at' => '2026-11-03T09:03:00Z', 'message_url' => 'https://t.me/doxlandnet/42', 'final_at' => '2026-11-03T10:00:00Z', 'updated_at' => '2026-11-03T10:00:00Z',
        ], 'a'), 'doxlandnet');
        $channel = $this->render('admin.channel', [
            'items' => [$announcement], 'state' => null, 'next' => null,
            'pastes' => ['Ab3dE5gH9jK1' => PasteMeta::fromArray(self::pasteJson(['title' => self::HOSTILE, 'owner_rank' => 'rich']))],
        ]);
        $this->assertStringContainsString('<span class="tag-danger">removed</span> <span class="meta">· automatic warning</span>', $channel);
        $this->assertStringContainsString('<a href="https://t.me/doxlandnet/42" rel="noopener noreferrer">[&nbsp;message&nbsp;]</a>', $channel);
        $this->assertStringContainsString('&lt;img src=x onerror=alert(1)&gt;', $channel);
        $this->assertStringNotContainsString('<img src=x', $channel);
        $this->assertStringContainsString('<bdi>alice_01</bdi></a>&nbsp;<span class="rank rank-rich"', $channel);
        $this->assertMatchesRegularExpression('#class="current"><span\s*>\[&nbsp;channel&nbsp;<span class="caret" aria-hidden="true">v</span>&nbsp;\]</span>#', $channel);
    }

    public function test_the_payment_and_telegram_audit_chains_render_like_the_core_chain(): void
    {
        $entries = [self::auditJson(['seq' => 2, 'reason' => self::HOSTILE, 'prev_hash' => str_repeat('a', 64), 'hash' => str_repeat('b', 64)]), self::auditJson(['seq' => 1, 'hash' => str_repeat('c', 64)])];
        $html = $this->render('admin.audit.pay', [
            'entries' => array_map(static fn (array $entry): ServiceAuditEntry => ServiceAuditEntry::from(Reader::pay($entry, 'audit'), ServiceAuditEntry::PAY_ACTORS, ServiceAuditEntry::PAY_TARGETS), $entries),
            'next' => null,
            'result' => ['web_ok' => true, 'web_checked' => 3, 'core_ok' => true, 'core_checked' => 4, 'pay_ok' => false, 'pay_checked' => 2, 'pay_bad' => 2, 'tg_ok' => true, 'tg_checked' => 0],
        ]);
        $this->assertStringContainsString('aria-current="page" >[&nbsp;payments&nbsp;]', $html);
        $this->assertStringContainsString('<span class="tag-danger" title="this entry does not link to the one below it">[!]</span>', $html);
        $this->assertStringContainsString('first bad entry at seq 2', $html);
        $this->assertStringContainsString('<th scope="row">telegram chain</th>', $html);
        $this->assertStringContainsString('qa_admin <span class="meta">(admin)</span>', $html);
        $this->assertStringContainsString('&lt;img src=x onerror=alert(1)&gt;&quot;&amp;&#039;', $html);
        $this->assertStringContainsString('<span class="meta" dir="ltr">amount=&quot;2200&quot; ledger_txn=7</span>', $html);
        $this->assertStringNotContainsString('<img src=x', $html);
    }

    public function test_the_user_page_shows_rank_telegram_and_channel_with_their_guarded_forms(): void
    {
        $subject = new User;
        $subject->forceFill(['id' => self::USER, 'username' => 'zoe_writes', 'role' => 'user', 'created_at' => CarbonImmutable::parse('2026-01-01T00:00:00Z'), 'password_changed_at' => CarbonImmutable::parse('2026-01-01T00:00:00Z')]);
        $data = [
            'subject' => $subject, 'twoFactor' => TwoFactorState::Off, 'sessionCount' => 0, 'bannedBy' => null, 'logins' => [], 'pastes' => [], 'notes' => [],
            'roles' => ['user', 'moderator', 'admin'], 'self' => false, 'isAdmin' => true, 'subjectRank' => 'rich',
            'payAccount' => PayAccount::from(Reader::pay(['rank' => 'rich', 'version' => 2, 'grants' => [], 'credit_cents' => 300, 'open_orders' => 0, 'frozen' => true], 'account')),
            'telegramLink' => TgLink::from(Reader::tg(['linked' => true, 'username' => 'zoe_tg', 'handle_shown' => false, 'hidden' => true, 'method' => 'deep_link', 'linked_at' => '2026-11-01T00:00:00Z', 'pending' => null], 'link')),
            'channelRestriction' => Restriction::fromArray(['id' => self::ITEM, 'user_id' => self::USER, 'reason' => self::HOSTILE, 'created_by' => self::USER, 'created_at' => '2026-11-02T00:00:00Z', 'expires_at' => null, 'lifted_at' => null, 'lifted_by' => null]),
        ];
        $html = $this->render('admin.users.show', $data);
        $this->assertStringContainsString('<h3><bdi>zoe_writes</bdi> <span class="rank rank-rich"', $html);
        $this->assertStringContainsString('<span class="tag-danger">payments frozen</span>', $html);
        $this->assertStringContainsString('<bdi dir="ltr">@zoe_tg</bdi> <span class="meta">· hidden by the user</span>', $html);
        $this->assertStringContainsString('until lifted', $html);
        $this->assertStringContainsString('&lt;img src=x onerror=alert(1)&gt;', $html);
        $this->assertStringNotContainsString('<img src=x', $html);
        $this->assertStringContainsString('/admin/users/zoe_writes/channel/unrestrict', $html);
        $this->assertStringNotContainsString('/admin/users/zoe_writes/channel/restrict"', $html);
        $rank = $this->form($html, '/admin/users/zoe_writes/rank');
        $this->assertStringContainsString('<option value="rich" selected>rich</option>', $rank);
        $this->assertStringContainsString('name="code" required', $rank);
        $this->assertStringContainsString('name="reason" required', $this->form($html, '/admin/users/zoe_writes/telegram/unlink'));
        $moderator = $this->render('admin.users.show', ['isAdmin' => false, 'payAccount' => null] + $data);
        $this->assertStringNotContainsString('rank and payments', $moderator);
        $this->assertStringNotContainsString('/rank"', $moderator);
        $this->assertStringNotContainsString('/telegram/unlink', $moderator);
        $this->assertStringContainsString('/channel/unrestrict', $moderator);
        $self = $this->render('admin.users.show', ['self' => true] + $data);
        $this->assertStringNotContainsString('/channel/unrestrict', $self);
        $this->assertStringNotContainsString('/rank"', $self);
    }

    public function test_the_paste_channel_block_shows_the_verdict_and_toggles_suppression(): void
    {
        $paste = PasteMeta::fromArray(self::pasteJson(['channel' => ['suppressed' => true, 'verdict' => 'flagged']]));
        $state = view('admin.pastes.partials.channel', ['paste' => $paste, 'announcement' => null, 'part' => 'state', 'errors' => new ViewErrorBag])->render();
        $this->assertStringContainsString('<span class="tag-danger">flagged</span>', $state);
        $this->assertStringContainsString('<span class="tag-danger">kept out of the channel and the lists</span>', $state);
        $this->assertStringContainsString('not tracked', $state);
        $this->assertStringNotContainsString('<form', $state);
        $form = view('admin.pastes.partials.channel', ['paste' => $paste, 'announcement' => null, 'part' => 'form', 'errors' => new ViewErrorBag])->render();
        $this->assertStringContainsString('<form method="post" action="http://127.0.0.1/admin/channel/pastes/Ab3dE5gH9jK1/unsuppress" class="pform" id="channel">', $form);
        $this->assertStringContainsString('[&nbsp;allow in the channel and the lists&nbsp;]', $form);
        $open = PasteMeta::fromArray(self::pasteJson(['channel' => ['suppressed' => false, 'verdict' => null]]));
        $this->assertStringContainsString('/admin/channel/pastes/Ab3dE5gH9jK1/suppress"', view('admin.pastes.partials.channel', ['paste' => $open, 'announcement' => null, 'part' => 'form', 'errors' => new ViewErrorBag])->render());
        $this->assertStringContainsString('none yet', view('admin.pastes.partials.channel', ['paste' => $open, 'announcement' => null, 'part' => 'state', 'errors' => new ViewErrorBag])->render());
    }

    public function test_staff_lists_mark_bio_pastes(): void
    {
        $html = view('admin.partials.paste-props', ['paste' => PasteMeta::fromArray(self::pasteJson(['visibility' => 'unlisted', 'purpose' => 'bio', 'comments_enabled' => false])), 'short' => true])->render();
        $this->assertStringContainsString('<span class="tag">[bio]</span>', $html);
    }

    /**
     * @param  view-string  $view
     * @param  array<string, mixed>  $data
     */
    private function render(string $view, array $data): string
    {
        return view($view, $data + ['errors' => new ViewErrorBag, 'isAdmin' => true, 'adminCounts' => ['review' => 2]])->render();
    }

    private function form(string $html, string $action): string
    {
        $found = preg_match('#<form method="post" action="http://127\.0\.0\.1'.preg_quote($action, '#').'"[^>]*>(.*?)</form>#s', $html, $match);
        $this->assertSame(1, $found, 'no form posting to '.$action);

        return $match[1];
    }

    private function firstControl(string $form): string
    {
        $found = preg_match('#<(button|input(?! type="hidden")|select)\b[^>]*>(?:</button>)?#', $form, $match);
        $this->assertSame(1, $found);

        return $match[0];
    }

    private function assertNoQueryStrings(string $html): void
    {
        preg_match_all('#(?:href|action|formaction)="([^"]*)"#', $html, $links);
        foreach ($links[1] as $link) {
            $this->assertStringNotContainsString('?', $link);
        }
    }

    private static function overview(): PayOverview
    {
        $zero = ['crypto' => 0, 'stars' => 0, 'credit' => 0];

        return PayOverview::from(Reader::pay([
            'switches' => ['crypto' => true, 'stars' => false], 'paused' => true, 'price_version' => 1,
            'revenue' => ['today' => ['crypto' => 2200, 'stars' => 2500, 'credit' => 0], '7d' => $zero, '30d' => $zero],
            'refunds' => ['usd_cents' => 0, 'stars' => 0], 'credit_outstanding_cents' => 300,
            'orders' => ['open' => ['crypto' => 2, 'stars' => 1, 'credit' => 0], 'underpaid' => 1, 'review' => 0, 'fulfilled' => 5],
            'review' => ['open' => 2, 'oldest_seconds' => 4320, 'by_kind' => ['underpaid' => 1, 'late' => 1]],
            'outbox' => ['pending' => 4, 'dead' => 1],
            'invariants' => ['id' => 9, 'finished_at' => '2026-11-03T09:00:00Z', 'ok' => false, 'unacknowledged' => true, 'violations' => 3],
        ], 'overview'));
    }

    private static function health(): PayHealth
    {
        return PayHealth::from(Reader::pay([
            'outbox' => ['core' => ['pending' => 0, 'dead' => 0], 'tgbot' => ['pending' => 2, 'dead' => 1]],
            'watchers' => [['network' => 'tron', 'state' => 'degraded', 'head' => 66_012_345, 'finalized' => 66_012_326, 'lag' => 0, 'last_ok_at' => '2026-11-03T09:14:05Z', 'last_error' => null,
                'endpoints' => [['name' => 'a', 'state' => 'ok', 'last_error' => null], ['name' => 'b', 'state' => 'down', 'last_error' => 'timeout']]]],
            'oracle' => [['asset' => 'BTC', 'state' => 'live', 'median_e8' => 10_001_234_000_000, 'dispersion_bps' => 100, 'computed_at' => '2026-11-03T09:14:00Z', 'sources' => [
                ['source' => 'coinbase', 'rate_e8' => 10_001_234_000_000, 'age_seconds' => 41, 'accepted' => true],
                ['source' => 'kraken', 'rate_e8' => null, 'age_seconds' => 900, 'accepted' => false],
                ['source' => 'binance', 'rate_e8' => 10_001_234_000_000, 'age_seconds' => 12, 'accepted' => true],
                ['source' => 'coingecko', 'rate_e8' => 10_001_234_000_000, 'age_seconds' => 30, 'accepted' => true],
            ]]],
            'networks' => [
                ['code' => 'tron', 'enabled' => true, 'assets' => [['code' => 'TRX', 'enabled' => true, 'contract' => null], ['code' => 'USDT', 'enabled' => true, 'contract' => 'TR7NHqjeKQxGTCi8q8ZY4pL8otSzgjLj6t']],
                    'address' => ['address' => self::TRON, 'fingerprint' => 'ABCD-EFGH-JKMN-PQRS', 'state' => 'active', 'activated_at' => '2026-11-01T00:00:00Z', 'integrity' => 'pin_mismatch'], 'xpub' => null,
                    'retired' => [['address' => 'TPL66VK2gCXNCD7EJg9pgJRfqcRazjhUZY', 'fingerprint' => 'ZZZZ-ZZZZ-ZZZZ-ZZZZ', 'retired_at' => '2026-10-01T00:00:00Z', 'watch_until' => '2026-12-01T00:00:00Z', 'integrity' => 'ok']]],
                ['code' => 'bitcoin', 'enabled' => false, 'assets' => [['code' => 'BTC', 'enabled' => false, 'contract' => null]], 'address' => null,
                    'xpub' => ['fingerprint' => 'ABCD-EFGH-JKMN-PQRT', 'state' => 'active', 'next_index' => 7, 'gap_limit' => 50, 'gap_used' => 3, 'integrity' => 'ok'], 'retired' => []],
            ],
        ], 'health'), PayInvariants::from(Reader::pay(['id' => 8, 'finished_at' => '2026-11-03T09:00:00Z', 'ok' => true, 'unacknowledged' => false, 'violations' => 0], 'invariants')));
    }

    private static function bot(): TgStatus
    {
        return TgStatus::from(Reader::tg([
            'mode' => 'polling', 'last_update_at' => '2026-11-03T09:14:00Z',
            'updates_pending' => ['payment' => 0, 'interactive' => 2, 'background' => 1],
            'ops_pending' => ['channel' => 1, 'private' => 0, 'probe' => 0],
            'channel' => ['id' => -1_001_234_567_890, 'rights_ok' => false, 'paused_until' => null, 'last_post_at' => '2026-11-03T09:10:00Z', 'queued' => 1],
            'feed' => ['after' => 42, 'lag_seconds' => 1],
            'stars' => ['enabled' => false],
            'announce' => ['enabled' => true],
        ], 'status'));
    }

    /**
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    private static function invoiceJson(array $overrides = []): array
    {
        return array_replace([
            'seq' => 1, 'network' => 'tron', 'asset' => 'USDT', 'decimals' => 6, 'address' => self::TRON, 'amount' => '22000213', 'amount_text' => '22.000213',
            'due_cents' => 2200, 'ton_comment' => null, 'sol_reference' => null, 'payment_uri' => null, 'state' => 'open',
            'created_at' => '2026-11-03T09:00:00Z', 'expires_at' => '2026-11-03T09:30:00Z', 'seconds_left' => 0,
            'transfers' => [['txid' => self::TXID, 'amount' => '22000213', 'amount_text' => '22.000213', 'state' => 'final', 'confirmations' => 20, 'needed' => 19, 'first_seen_at' => '2026-11-03T09:01:00Z',
                'to_address' => self::TRON, 'block_height' => 66_012_300, 'block_hash' => str_repeat('0a', 32), 'block_time' => '2026-11-03T09:01:30Z', 'value_cents' => 2200]],
        ], $overrides);
    }

    /**
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    private static function orderJson(array $overrides = [], bool $admin = false): array
    {
        return array_replace([
            'ref' => self::REF, 'product' => 'elite', 'rank_from' => 'none', 'rank_to' => 'elite', 'method' => 'crypto', 'origin' => 'site', 'currency' => 'USD',
            'price' => 2500, 'credit_applied_cents' => 300, 'funded' => 0, 'due' => 2200, 'state' => 'open',
            'created_at' => '2026-11-03T09:00:00Z', 'expires_at' => '2026-11-03T09:30:00Z', 'seconds_left' => 1781, 'settled_at' => null,
            'invoices' => [self::invoiceJson()], 'stars' => null, 'review' => null,
            'actions' => ['cancel' => false, 'remainder' => false, 'claim' => false, 'stars_link' => false],
        ], $admin ? ['user_id' => self::USER] : [], $overrides);
    }

    /** @param array<string, mixed> $overrides */
    private static function order(array $overrides = [], bool $admin = false): PayOrder
    {
        return PayOrder::from(Reader::pay(self::orderJson($overrides, $admin), 'order'), $admin);
    }

    /** @return array<string, mixed> */
    private static function ledgerJson(): array
    {
        return ['id' => 7, 'kind' => 'payment.crypto', 'idem_key' => 'payment.crypto:'.self::TRANSFER, 'created_at' => '2026-11-03T09:05:00Z', 'order_ref' => self::REF, 'entries' => [
            ['account' => 'receipts:tron:USDT', 'currency' => 'USD', 'amount' => 2200],
            ['account' => 'order:0199a2b4', 'currency' => 'USD', 'amount' => -2200],
        ]];
    }

    /** @return array<string, mixed> */
    private static function transferJson(): array
    {
        return [
            'id' => self::TRANSFER, 'network' => 'tron', 'asset' => 'USDT', 'decimals' => 6, 'txid' => self::TXID, 'position' => 'ev:0', 'to_address' => self::TRON, 'memo' => null, 'reference' => null,
            'amount' => '21400213', 'amount_text' => '21.400213', 'state' => 'seen', 'match' => 'review', 'confirmations' => 0, 'needed' => 19,
            'block_height' => null, 'block_hash' => null, 'block_time' => null, 'first_seen_at' => '2026-11-03T09:01:00Z', 'finalized_at' => null,
            'value_cents' => 2140, 'order_ref' => self::REF, 'invoice_seq' => 1,
        ];
    }

    /** @param array<string, mixed> $overrides */
    private static function review(array $overrides = []): PayReviewItem
    {
        return PayReviewItem::from(Reader::pay(array_replace([
            'id' => self::ITEM, 'kind' => 'underpaid', 'state' => 'open', 'created_at' => '2026-11-03T09:12:00Z',
            'transfer' => array_replace(self::transferJson(), ['state' => 'final', 'match' => 'matched', 'finalized_at' => '2026-11-03T09:05:00Z', 'block_height' => 66_012_300, 'block_hash' => str_repeat('0a', 32), 'block_time' => '2026-11-03T09:05:00Z']),
            'order' => self::orderJson(['state' => 'underpaid', 'funded' => 2140, 'due' => 60, 'seconds_left' => 0, 'invoices' => [self::invoiceJson(['state' => 'partial'])]], true),
            'stars_payment' => null,
            'details' => ['note' => self::HOSTILE],
            'suggestions' => [],
            'allowed' => ['accept_shortfall', 'to_credit', 'refunded'],
            'resolution' => null, 'resolved_at' => null, 'resolved_by' => null, 'resolution_reason' => null,
        ], $overrides), 'review'));
    }

    /**
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    private static function auditJson(array $overrides = []): array
    {
        return array_replace([
            'seq' => 1, 'at' => '2026-11-03T09:00:00Z', 'actor_type' => 'admin', 'actor_id' => self::USER, 'actor_name' => 'qa_admin', 'action' => 'order.refund',
            'target_type' => 'order', 'target_id' => self::REF, 'reason' => '', 'details' => ['ledger_txn' => 7, 'amount' => '2200'],
            'prev_hash' => str_repeat('0', 64), 'hash' => str_repeat('d', 64),
        ], $overrides);
    }

    /**
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    private static function pasteJson(array $overrides = []): array
    {
        return array_replace([
            'id' => 'Ab3dE5gH9jK1', 'title' => 'nginx notes', 'owner_id' => self::USER, 'owner_name' => 'alice_01', 'owner_rank' => null, 'syntax' => 'text',
            'visibility' => 'public', 'status' => 'active', 'tombstone_reason' => null, 'encrypted' => false, 'burn_after_read' => false,
            'has_password' => false, 'comments_enabled' => true, 'size_bytes' => 1234, 'line_count' => 48, 'views' => 3, 'comment_count' => 0,
            'pinned' => false, 'created_at' => '2026-11-03T09:00:00Z', 'expires_at' => null, 'status_changed_at' => null,
        ], $overrides);
    }
}

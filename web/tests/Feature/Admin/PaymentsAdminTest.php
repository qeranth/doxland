<?php

declare(strict_types=1);

namespace Tests\Feature\Admin;

use App\Models\User;
use Illuminate\Foundation\Testing\RefreshDatabase;
use Illuminate\Support\Facades\Http;
use Tests\Feature\Account\Concerns\UsesAccounts;
use Tests\Support\PayFixtures;
use Tests\TestCase;

final class PaymentsAdminTest extends TestCase
{
    use RefreshDatabase;
    use UsesAccounts;

    private User $admin;

    private string $secret;

    private string $orderPath;

    protected function setUp(): void
    {
        parent::setUp();
        Http::fake([
            self::CORE.'/stats' => Http::response(['active_pastes' => 1, 'pastes_last_24h' => 1]),
            self::CORE.'/mod/stats' => Http::response(self::statsJson()),
        ]);
        $this->admin = $this->makeUser('qa_admin', 'admin');
        $this->secret = $this->enableTotp($this->admin);
        $this->orderPath = '/admin/payments/orders/'.PayFixtures::REF;
    }

    private function code(): string
    {
        $this->travel(31)->seconds();

        return $this->totpCode($this->secret);
    }

    private function adminOrder(): void
    {
        $this->pay('GET /admin/orders/'.PayFixtures::REF, Http::response([
            'order' => PayFixtures::order(['state' => 'fulfilled', 'settled_at' => '2026-11-03T09:10:00Z', 'seconds_left' => 0, 'user_id' => PayFixtures::USER_ID,
                'actions' => ['cancel' => false, 'remainder' => false, 'claim' => false, 'stars_link' => false]]),
            'claims' => [['id' => PayFixtures::UUID_A, 'network' => 'tron', 'txid' => PayFixtures::TXID, 'outcome' => 'matched', 'created_at' => '2026-11-03T09:06:00Z']],
            'review' => [],
            'ledger' => [PayFixtures::ledgerTxn()],
            'stars' => [],
            'refunds' => [],
        ]));
    }

    public function test_payment_pages_are_admin_only(): void
    {
        $this->signIn($this->staff());
        foreach (['/admin/payments', '/admin/payments/health', '/admin/payments/orders', '/admin/payments/review', '/admin/payments/prices', '/admin/ranks', '/admin/audit/pay', '/admin/audit/tg'] as $path) {
            $this->get($path)->assertNotFound();
        }
        $this->post($this->orderPath.'/refund', ['reason' => 'x', 'confirm' => '1'])->assertNotFound();
        $this->post('/admin/users/qa_admin/rank', ['rank' => 'elite', 'reason' => 'x', 'confirm' => '1'])->assertNotFound();
        $this->assertSame([], $this->serviceRequests('pay', 'GET /admin/overview'));
    }

    public function test_admin_pages_render_the_pay_and_tg_views(): void
    {
        $this->signIn($this->admin);
        $this->pay('GET /admin/overview', Http::response(PayFixtures::overview()));
        $this->pay('GET /admin/health', Http::response(PayFixtures::health()));
        $this->pay('GET /admin/networks', Http::response(['networks' => [PayFixtures::network()]]));
        $this->pay('GET /admin/ledger', Http::response(['items' => [PayFixtures::ledgerTxn()], 'next' => null]));
        $this->pay('GET /admin/orders', Http::response(['items' => [PayFixtures::orderSummary(['user_id' => $this->admin->id])], 'next' => 'CursorCursorCursor01']));
        $this->pay('GET /admin/transfers', Http::response(['items' => [PayFixtures::adminTransfer()], 'next' => null]));
        $this->pay('GET /admin/transfers/'.PayFixtures::UUID_B, Http::response(['transfer' => PayFixtures::adminTransfer(), 'review' => [PayFixtures::reviewItem()], 'ledger' => []]));
        $this->pay('GET /admin/review', Http::response(['items' => [PayFixtures::reviewItem()], 'next' => null]));
        $this->pay('GET /admin/review/'.PayFixtures::UUID_A, Http::response(['item' => PayFixtures::reviewItem()]));
        $this->pay('GET /admin/stars', Http::response(['items' => [PayFixtures::starsPayment()], 'next' => null]));
        $this->pay('GET /admin/stars/'.PayFixtures::UUID_B, Http::response(['payment' => PayFixtures::starsPayment()]));
        $this->pay('GET /admin/prices', Http::response(['current' => PayFixtures::priceSet(), 'history' => [PayFixtures::priceSet()]]));
        $this->pay('GET /admin/ranks', Http::response(['items' => [['user_id' => $this->admin->id, 'rank' => 'elite', 'version' => 3, 'changed_at' => '2026-11-03T09:00:00Z']], 'next' => null]));
        $this->pay('GET /admin/audit', Http::response(['items' => [PayFixtures::auditEntry(1, str_repeat('0', 64))], 'next_before' => null]));
        $this->tg('GET /status', Http::response('', 500));
        $this->tg('GET /audit', Http::response(['items' => [PayFixtures::auditEntry(1, str_repeat('0', 64), ['actor_type' => 'tgbot_user', 'action' => 'link.create', 'target_type' => 'link'])], 'next_before' => null]));
        $this->adminOrder();

        $this->get('/admin/payments')->assertOk()->assertViewHas('overview');
        $this->get('/admin/payments/health')->assertOk()->assertViewHas('bot', null);
        $this->get('/admin/payments/networks')->assertOk();
        $this->get('/admin/payments/ledger')->assertOk();
        $this->get('/admin/payments/orders')->assertOk()->assertViewHas('usernames', [$this->admin->id => 'qa_admin'])
            ->assertViewHas('next', 'http://127.0.0.1/admin/payments/orders/after/CursorCursorCursor01');
        $this->get('/admin/payments/orders/status/open')->assertOk()->assertViewHas('state', 'open');
        $this->get('/admin/payments/orders/status/bogus')->assertNotFound();
        $this->get($this->orderPath)->assertOk()->assertViewHas('forms', ['refund' => true]);
        $this->get('/admin/payments/transfers')->assertOk();
        $this->get('/admin/payments/transfers/'.PayFixtures::UUID_B)->assertOk();
        $this->get('/admin/payments/review')->assertOk()->assertViewHas('state', 'open');
        $this->get('/admin/payments/review/'.PayFixtures::UUID_A)->assertOk();
        $this->get('/admin/payments/stars')->assertOk();
        $this->get('/admin/payments/stars/'.PayFixtures::UUID_B)->assertOk()->assertViewHas('forms', ['refund' => true]);
        $this->get('/admin/payments/prices')->assertOk();
        $this->get('/admin/ranks')->assertOk()->assertViewHas('usernames', [$this->admin->id => 'qa_admin']);
        $this->get('/admin/ranks/elite')->assertOk()->assertViewHas('rank', 'elite');
        $this->get('/admin/audit/pay')->assertOk();
        $this->get('/admin/audit/tg')->assertOk();
        $this->assertStringContainsString('state=open', $this->serviceRequests('pay', 'GET /admin/orders')[1]->url());
        $this->assertStringContainsString('state=open', $this->serviceRequests('pay', 'GET /admin/review')[0]->url());
        $this->assertSame([], $this->auditActions());
    }

    public function test_a_crypto_refund_needs_reauth_reason_confirm_and_a_fresh_second_factor(): void
    {
        $this->adminOrder();
        $this->pay('POST /admin/orders/'.PayFixtures::REF.'/refund', Http::response(['order' => PayFixtures::order([
            'state' => 'refunded', 'settled_at' => '2026-11-03T09:10:00Z', 'seconds_left' => 0, 'user_id' => PayFixtures::USER_ID,
            'actions' => ['cancel' => false, 'remainder' => false, 'claim' => false, 'stars_link' => false],
        ])]));
        $fields = ['network' => 'tron', 'asset' => 'USDT', 'amount' => '25.5', 'txid' => mb_strtoupper(PayFixtures::TXID), 'reason' => 'customer asked'];

        $this->signIn($this->admin, true, false);
        $this->post($this->orderPath.'/refund', $fields + ['confirm' => '1', 'code' => $this->totpCode($this->secret)])->assertRedirect('/account/reauth');

        $this->signIn($this->admin);
        $this->post($this->orderPath.'/refund', $fields + ['code' => $this->code()])->assertSessionHasErrors('action');
        $this->post($this->orderPath.'/refund', array_merge($fields, ['amount' => '25.1234567']) + ['confirm' => '1', 'code' => $this->code()])->assertSessionHasErrors('amount');
        $this->post($this->orderPath.'/refund', array_merge($fields, ['asset' => 'BTC']) + ['confirm' => '1'])->assertSessionHasErrors('asset');
        $this->post($this->orderPath.'/refund', $fields + ['confirm' => '1', 'code' => '000000'])->assertSessionHasErrors('code');
        $this->assertSame([], $this->serviceRequests('pay', 'POST /admin/orders/'.PayFixtures::REF.'/refund'));

        $this->post($this->orderPath.'/refund', $fields + ['confirm' => '1', 'code' => $this->code()])->assertRedirect($this->orderPath)->assertSessionHas('notice.type', 'ok');
        [$request] = $this->serviceRequests('pay', 'POST /admin/orders/'.PayFixtures::REF.'/refund');
        $this->assertTrue(self::signedFor($request, 'pay'));
        $this->assertSame('user:'.$this->admin->id.':admin', $request->header('X-Doxland-Actor')[0]);
        $this->assertSame(['network' => 'tron', 'asset' => 'USDT', 'amount' => '25500000', 'txid' => PayFixtures::TXID, 'reason' => 'customer asked'], self::bodyOf($request));
        $this->assertSame(['admin.pay.order.refund'], $this->auditActions());
        $this->assertSame('25500000', $this->auditDetails()['amount'] ?? null);
    }

    public function test_refund_refusals_from_pay_are_shown_and_not_audited(): void
    {
        $this->signIn($this->admin);
        $this->pay('POST /admin/orders/'.PayFixtures::REF.'/refund', Http::sequence()
            ->push(['error' => ['code' => 'duplicate', 'message' => 'x']], 409)
            ->push(['error' => ['code' => 'refund_order_not_latest', 'message' => 'x']], 409)
            ->push(['error' => ['code' => 'payments_paused', 'message' => 'x']], 503));
        $fields = ['network' => 'tron', 'asset' => 'USDT', 'amount' => '25', 'txid' => PayFixtures::TXID, 'reason' => 'r', 'confirm' => '1'];
        $this->post($this->orderPath.'/refund', $fields + ['code' => $this->code()])->assertSessionHasErrors('txid');
        $this->post($this->orderPath.'/refund', $fields + ['code' => $this->code()])->assertSessionHasErrors('action');
        $this->post($this->orderPath.'/refund', $fields + ['code' => $this->code()])->assertSessionHasErrors('action');
        $this->assertSame([], $this->auditActions());
    }

    public function test_review_resolutions_are_checked_against_the_item_and_sent_complete(): void
    {
        $this->signIn($this->admin);
        $customer = $this->makeUser('zoe_writes');
        $this->pay('GET /admin/review/'.PayFixtures::UUID_A, Http::response(['item' => PayFixtures::reviewItem()]));
        $this->pay('POST /admin/review/'.PayFixtures::UUID_A.'/resolve', Http::response(['item' => PayFixtures::reviewItem([
            'state' => 'resolved', 'allowed' => [], 'resolution' => 'to_credit', 'resolved_at' => '2026-11-03T10:00:00Z', 'resolved_by' => $this->admin->id, 'resolution_reason' => 'r',
        ])]));
        $path = '/admin/payments/review/'.PayFixtures::UUID_A.'/resolve';
        $this->post($path, ['action' => 'credit_order', 'order_ref' => PayFixtures::REF, 'reason' => 'r', 'confirm' => '1'])->assertSessionHasErrors('action');
        $this->post($path, ['action' => 'to_credit', 'username' => 'nobody_here', 'reason' => 'r', 'confirm' => '1'])->assertSessionHasErrors('username');
        $this->post($path, ['action' => 'refunded', 'refund_network' => 'tron', 'reason' => 'r', 'confirm' => '1'])->assertSessionHasErrors('refund_asset');
        $this->assertSame([], $this->serviceRequests('pay', 'POST /admin/review/'.PayFixtures::UUID_A.'/resolve'));

        $this->post($path, ['action' => 'to_credit', 'username' => ' ZOE_writes ', 'reason' => 'kept as credit', 'confirm' => '1', 'code' => $this->code()])
            ->assertRedirect('/admin/payments/review/'.PayFixtures::UUID_A)->assertSessionHas('notice.type', 'ok');
        $this->assertSame([
            'action' => 'to_credit',
            'order_ref' => null,
            'user_id' => $customer->id,
            'value_cents' => null,
            'refund' => null,
            'reason' => 'kept as credit',
        ], self::bodyOf($this->serviceRequests('pay', 'POST /admin/review/'.PayFixtures::UUID_A.'/resolve')[0]));
        $this->assertSame(['admin.pay.review.resolve'], $this->auditActions());
    }

    public function test_a_refunded_resolution_carries_the_exact_refund_and_unattributed_values_parse_exactly(): void
    {
        $this->signIn($this->admin);
        $item = PayFixtures::reviewItem(['kind' => 'unattributed', 'allowed' => ['to_credit', 'refunded', 'ignored'], 'order' => null, 'suggestions' => []]);
        $this->pay('GET /admin/review/'.PayFixtures::UUID_A, Http::response(['item' => $item]));
        $this->pay('POST /admin/review/'.PayFixtures::UUID_A.'/resolve', Http::response(['item' => $item]));
        $this->makeUser('zoe_writes');
        $path = '/admin/payments/review/'.PayFixtures::UUID_A.'/resolve';
        $this->post($path, ['action' => 'to_credit', 'username' => 'zoe_writes', 'value_usd' => '21.4', 'reason' => 'r', 'confirm' => '1'])->assertSessionHasErrors('value_usd');
        $this->post($path, ['action' => 'to_credit', 'username' => 'zoe_writes', 'value_usd' => '21.40', 'reason' => 'r', 'confirm' => '1', 'code' => $this->code()])->assertSessionHas('notice.type', 'ok');
        $this->post($path, ['action' => 'refunded', 'refund_network' => 'tron', 'refund_asset' => 'USDT', 'refund_amount' => '21.400213', 'refund_txid' => PayFixtures::TXID,
            'reason' => 'sent back', 'confirm' => '1', 'code' => $this->code()])->assertSessionHas('notice.type', 'ok');
        $sent = $this->serviceRequests('pay', 'POST /admin/review/'.PayFixtures::UUID_A.'/resolve');
        $this->assertSame(2140, self::bodyOf($sent[0])['value_cents']);
        $this->assertSame(['network' => 'tron', 'asset' => 'USDT', 'amount' => '21400213', 'txid' => PayFixtures::TXID], self::bodyOf($sent[1])['refund']);
    }

    public function test_a_stars_refund_is_requested_once_per_click_and_audited(): void
    {
        $this->signIn($this->admin);
        $this->pay('POST /admin/stars/'.PayFixtures::UUID_B.'/refund', Http::sequence()
            ->push(['payment' => PayFixtures::starsPayment(['state' => 'refund_requested', 'refund' => ['kind' => 'admin', 'state' => 'requested', 'reason' => 'r',
                'requested_by' => $this->admin->id, 'last_error' => null, 'done_at' => null]])], 202)
            ->push(['error' => ['code' => 'refund_not_allowed', 'message' => 'x']], 409));
        $path = '/admin/payments/stars/'.PayFixtures::UUID_B.'/refund';
        $this->post($path, ['reason' => 'r'])->assertSessionHasErrors('action');
        $this->post($path, ['reason' => 'r', 'confirm' => '1', 'code' => $this->code()])->assertSessionHas('notice.type', 'ok');
        $this->post($path, ['reason' => 'r', 'confirm' => '1', 'code' => $this->code()])->assertSessionHasErrors('action');
        $this->assertSame(['reason' => 'r'], self::bodyOf($this->serviceRequests('pay', 'POST /admin/stars/'.PayFixtures::UUID_B.'/refund')[0]));
        $this->assertSame(['admin.pay.stars.refund'], $this->auditActions());
    }

    public function test_price_changes_go_through_a_session_preview_and_apply_exactly_once(): void
    {
        $this->signIn($this->admin);
        $this->pay('GET /admin/prices', Http::response(['current' => PayFixtures::priceSet(['version' => 4]), 'history' => []]));
        $this->pay('POST /admin/prices/preview', Http::response(PayFixtures::preview(['current_version' => 4])));
        $this->pay('POST /admin/prices', Http::response(['price_set' => PayFixtures::priceSet(['version' => 5, 'rich_usd_cents' => 1200, 'elite_usd_cents' => 3000,
            'created_by' => $this->admin->id, 'reason' => 'raise'])], 201));
        $this->post('/admin/payments/prices/preview', ['rich_usd' => '12', 'elite_usd' => '30.00', 'stars_per_usd' => '100', 'reason' => 'raise'])->assertSessionHasErrors('rich_usd');
        $this->post('/admin/payments/prices/preview', ['rich_usd' => '12.00', 'elite_usd' => '12.50', 'stars_per_usd' => '100', 'reason' => 'raise'])->assertSessionHasErrors('elite_usd');
        $this->post('/admin/payments/prices/preview', ['rich_usd' => '12.00', 'elite_usd' => '30.00', 'stars_per_usd' => '1000', 'reason' => 'raise'])->assertSessionHasErrors('stars_per_usd');
        $this->assertSame([], $this->serviceRequests('pay', 'POST /admin/prices/preview'));

        $response = $this->post('/admin/payments/prices/preview', ['rich_usd' => '12.00', 'elite_usd' => '30.00', 'stars_per_usd' => '100', 'reason' => 'raise']);
        $location = (string) $response->headers->get('Location');
        $this->assertMatchesRegularExpression('#/admin/payments/prices/preview/[A-Za-z0-9_-]{43}\z#', $location);
        $token = mb_substr($location, -43);
        $this->assertSame(['rich_usd_cents' => 1200, 'elite_usd_cents' => 3000, 'stars_per_usd' => 100, 'expected_version' => 4], self::bodyOf($this->serviceRequests('pay', 'POST /admin/prices/preview')[0]));
        $this->get($location)->assertOk()->assertViewHas('token', $token);
        $this->get('/admin/payments/prices/preview/'.str_repeat('A', 43))->assertNotFound();

        $apply = '/admin/payments/prices/preview/'.$token.'/apply';
        $this->post($apply, ['code' => $this->code()])->assertSessionHasErrors('action');
        $this->post($apply, ['confirm' => '1', 'code' => $this->code()])->assertRedirect('/admin/payments/prices')->assertSessionHas('notice.type', 'ok');
        $this->assertSame(['rich_usd_cents' => 1200, 'elite_usd_cents' => 3000, 'stars_per_usd' => 100, 'expected_version' => 4, 'reason' => 'raise'],
            self::bodyOf($this->serviceRequests('pay', 'POST /admin/prices')[0]));
        $this->post($apply, ['confirm' => '1', 'code' => $this->code()])->assertSessionHasErrors('action');
        $this->assertCount(1, $this->serviceRequests('pay', 'POST /admin/prices'));
        $this->assertSame(['admin.pay.price.set'], $this->auditActions());
    }

    public function test_rescans_and_invariant_runs_are_audited(): void
    {
        $this->signIn($this->admin);
        $this->pay('POST /admin/watchers/tron/rescan', Http::sequence()->push(['error' => ['code' => 'too_far', 'message' => 'x']], 422)->push(['ok' => true]));
        $this->pay('POST /admin/invariants/verify', Http::response(['ok' => false, 'violations' => [['check' => 3, 'detail' => 'order balance']]]));
        $this->post('/admin/payments/watchers/tron/rescan', ['from' => '12a', 'reason' => 'r', 'confirm' => '1'])->assertSessionHasErrors('from');
        $this->post('/admin/payments/watchers/dogecoin/rescan', ['from' => '1', 'reason' => 'r', 'confirm' => '1'])->assertNotFound();
        $this->post('/admin/payments/watchers/tron/rescan', ['from' => '66000000', 'reason' => 'outage', 'confirm' => '1', 'code' => $this->code()])->assertSessionHasErrors('from');
        $this->post('/admin/payments/watchers/tron/rescan', ['from' => '66000000', 'reason' => 'outage', 'confirm' => '1', 'code' => $this->code()])->assertSessionHas('notice.type', 'ok');
        $this->assertSame(['from' => 66000000, 'reason' => 'outage'], self::bodyOf($this->serviceRequests('pay', 'POST /admin/watchers/tron/rescan')[1]));
        $this->post('/admin/payments/ledger/verify')->assertRedirect('/admin/payments/health')->assertSessionHas('notice.type', 'error');
        $this->assertSame(['admin.pay.watcher.rescan', 'admin.pay.invariants.verify'], $this->auditActions());
    }

    public function test_money_actions_are_limited_per_admin(): void
    {
        $this->signIn($this->admin);
        for ($i = 0; $i < 60; $i++) {
            $this->post('/admin/payments/stars/'.PayFixtures::UUID_B.'/refund', ['reason' => 'r', 'confirm' => '1', 'code' => 'nope'])->assertSessionHasErrors('code');
        }
        $this->post('/admin/payments/stars/'.PayFixtures::UUID_B.'/refund', ['reason' => 'r', 'confirm' => '1', 'code' => 'nope'])->assertSessionHasErrors('action');
        $this->assertSame([], $this->serviceRequests('pay', 'POST /admin/stars/'.PayFixtures::UUID_B.'/refund'));
    }
}

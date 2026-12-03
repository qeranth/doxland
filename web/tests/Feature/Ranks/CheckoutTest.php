<?php

declare(strict_types=1);

namespace Tests\Feature\Ranks;

use App\Auth\Keys;
use App\Core\Actor;
use App\Core\Ranks;
use App\Models\User;
use App\Pay\PayClient;
use App\Support\FormTokens;
use App\Support\MaskedTokens;
use Carbon\CarbonImmutable;
use Illuminate\Foundation\Testing\RefreshDatabase;
use Illuminate\Http\Client\Request;
use Illuminate\Support\Facades\Http;
use Illuminate\Testing\TestResponse;
use Symfony\Component\HttpFoundation\Response;
use Tests\Feature\Account\Concerns\UsesAccounts;
use Tests\Support\PayFixtures;
use Tests\TestCase;

final class CheckoutTest extends TestCase
{
    use RefreshDatabase;
    use UsesAccounts;

    private User $user;

    protected function setUp(): void
    {
        parent::setUp();
        $this->user = $this->makeUser('alice_01');
        $this->pay('GET /catalog', Http::response(PayFixtures::catalog()));
    }

    private function token(): string
    {
        return MaskedTokens::mask($this->app->make(FormTokens::class)->issue('checkout'));
    }

    /**
     * @param  array<string, string>  $fields
     * @return TestResponse<Response>
     */
    private function checkout(string $token, array $fields = []): TestResponse
    {
        return $this->post('/ranks/buy/elite', $fields + ['form_token' => $token, 'method' => 'crypto', 'network' => 'tron', 'asset' => 'USDT', 'use_credit' => '1']);
    }

    public function test_the_ranks_page_shows_tiers_and_prices_to_guests_and_caches_the_catalog(): void
    {
        $this->pay('GET /catalog', Http::response(PayFixtures::catalog([], false)));
        $this->get('/ranks')->assertOk()->assertViewHas('signedIn', false)->assertViewHas('rank', null)
            ->assertViewHas('channelUrl', 'https://t.me/doxlandnet');
        $this->get('/ranks')->assertOk();
        $this->assertCount(1, $this->serviceRequests('pay', 'GET /catalog'));
        [$request] = $this->serviceRequests('pay', 'GET /catalog');
        $this->assertSame('anon', $request->header('X-Doxland-Actor')[0]);
        $this->assertSame('-', $request->header('X-Doxland-Client-Ip')[0]);
        $this->assertTrue(self::signedFor($request, 'pay'));
    }

    public function test_a_signed_in_catalog_is_never_cached_and_names_the_account(): void
    {
        $this->signIn($this->user);
        $this->get('/ranks')->assertOk()->assertViewHas('signedIn', true);
        $this->get('/ranks')->assertOk();
        $requests = $this->serviceRequests('pay', 'GET /catalog');
        $this->assertCount(2, $requests);
        $this->assertSame('user:'.$this->user->id.':user', $requests[0]->header('X-Doxland-Actor')[0]);
        $this->assertSame('alice_01', $requests[0]->header('X-Doxland-Actor-Name')[0]);
    }

    public function test_a_catalog_that_breaks_the_contract_renders_the_unavailable_page(): void
    {
        $this->pay('GET /catalog', Http::response(PayFixtures::catalog(['price_version' => '1'], false)));
        $this->get('/ranks')->assertStatus(503)->assertHeader('Retry-After', '30')
            ->assertSee($this->t('common.errors.codes.payments_unavailable'));
        $this->pay('GET /catalog', Http::response(PayFixtures::catalog([], true)));
        $this->get('/ranks')->assertStatus(503);
    }

    public function test_checkout_needs_an_account(): void
    {
        $this->get('/ranks/buy/elite')->assertRedirect('/login/back/ranks/buy/elite');
        $this->post('/ranks/buy/elite', ['method' => 'stars'])->assertRedirect('/login');
        $this->signIn($this->user);
        $this->get('/ranks/buy/gold')->assertNotFound();
        $this->get('/ranks/buy/elite')->assertOk()->assertViewHas('product', 'elite')->assertViewHas('creditCents', 300)
            ->assertViewHas('networks', [['code' => 'tron', 'name' => 'TRON', 'assets' => ['TRX', 'USDT']]]);
        $this->assertSame([], $this->serviceRequests('pay', 'POST /orders'));
    }

    public function test_a_crypto_order_is_created_once_with_a_derived_idempotency_key(): void
    {
        $this->signIn($this->user);
        $this->pay('POST /orders', Http::response(['order' => PayFixtures::order()], 201));
        $token = $this->token();
        $this->checkout($token)->assertStatus(303)->assertRedirect('/ranks/orders/'.PayFixtures::REF);
        [$request] = $this->serviceRequests('pay', 'POST /orders');
        $this->assertTrue(self::signedFor($request, 'pay'));
        $raw = (string) MaskedTokens::unmask($token);
        $expected = mb_substr(rtrim(strtr(base64_encode(hash_hmac('sha256', $raw, hash_hkdf('sha256', Keys::appKey(), 32, 'doxland-pay-idem-v1'), true)), '+/', '-_'), '='), 0, 43);
        $this->assertSame([
            'product' => 'elite',
            'method' => 'crypto',
            'network' => 'tron',
            'asset' => 'USDT',
            'use_credit' => true,
            'idempotency_key' => $expected,
            'origin' => 'site',
            'locale' => 'en',
        ], self::bodyOf($request));
        $this->assertNotSame(FormTokens::idempotencyKey($raw), $expected);

        $this->checkout($token)->assertStatus(303)->assertRedirect('/ranks/orders/'.PayFixtures::REF);
        $this->checkout(MaskedTokens::mask($raw))->assertStatus(303)->assertRedirect('/ranks/orders/'.PayFixtures::REF);
        $this->checkout($raw)->assertSessionHasErrors('form_token');
        $this->assertCount(1, $this->serviceRequests('pay', 'POST /orders'));
    }

    public function test_stars_and_credit_orders_carry_no_network_even_when_the_form_posts_one(): void
    {
        $this->signIn($this->user);
        $this->pay('POST /orders', Http::response(['order' => PayFixtures::starsOrder()], 201));
        $this->post('/ranks/buy/elite', ['form_token' => $this->token(), 'method' => 'stars'])->assertRedirect('/ranks/orders/'.PayFixtures::REF);
        $this->post('/ranks/buy/elite', ['form_token' => $this->token(), 'method' => 'stars', 'network' => 'tron', 'asset' => 'USDT', 'use_credit' => '1'])
            ->assertRedirect('/ranks/orders/'.PayFixtures::REF);
        $this->post('/ranks/buy/elite', ['form_token' => $this->token(), 'method' => 'credit', 'network' => 'nonsense'])->assertRedirect('/ranks/orders/'.PayFixtures::REF);
        foreach ($this->serviceRequests('pay', 'POST /orders') as $request) {
            $body = self::bodyOf($request);
            $this->assertNull($body['network']);
            $this->assertNull($body['asset']);
            $this->assertFalse($body['use_credit']);
        }
        $this->assertSame('credit', self::bodyOf($this->serviceRequests('pay', 'POST /orders')[2])['method']);
    }

    public function test_invalid_input_is_refused_before_pay_is_called(): void
    {
        $this->signIn($this->user);
        $this->post('/ranks/buy/elite', ['method' => 'crypto'])->assertRedirect('/ranks/buy/elite')->assertSessionHasErrors('form_token');
        $this->checkout($this->token(), ['method' => 'card'])->assertSessionHasErrors('method');
        $this->checkout($this->token(), ['network' => 'dogecoin'])->assertSessionHasErrors('network');
        $this->checkout($this->token(), ['asset' => 'USDC'])->assertSessionHasErrors('asset');
        $this->checkout($this->token(), ['asset' => 'BTC'])->assertSessionHasErrors('asset');
        $this->post('/ranks/buy/upgrade', ['form_token' => 'x', 'method' => 'stars'])->assertSessionHasErrors('form_token');
        $this->assertSame([], $this->serviceRequests('pay', 'POST /orders'));
    }

    public function test_pay_refusals_land_on_their_fields_and_keep_the_token_reusable(): void
    {
        $this->signIn($this->user);
        $this->pay('POST /orders', Http::sequence()
            ->push(['error' => ['code' => 'network_unavailable', 'message' => 'x']], 409)
            ->push(['error' => ['code' => 'too_many_orders', 'message' => 'x', 'retry_after' => 600]], 429)
            ->push(['error' => ['code' => 'account_frozen', 'message' => 'x']], 403)
            ->push(['order' => PayFixtures::order()], 201));
        $token = $this->token();
        $this->checkout($token)->assertSessionHasErrors('network')->assertSessionHasInput('network', 'tron');
        $this->checkout($token)->assertSessionHasErrors('form');
        $this->checkout($token)->assertSessionHasErrors('form');
        $this->checkout($token)->assertRedirect('/ranks/orders/'.PayFixtures::REF);
        $keys = array_map(static fn (Request $request): string => (string) json_encode(self::bodyOf($request)['idempotency_key'] ?? null), $this->serviceRequests('pay', 'POST /orders'));
        $this->assertCount(4, $keys);
        $this->assertCount(1, array_unique($keys));
    }

    public function test_an_idempotency_mismatch_retires_the_token(): void
    {
        $this->signIn($this->user);
        $this->pay('POST /orders', Http::response(['error' => ['code' => 'idempotency_key_mismatch', 'message' => 'x']], 422));
        $token = $this->token();
        $this->checkout($token)->assertSessionHasErrors('form_token');
        $this->checkout($token)->assertSessionHasErrors('form_token');
        $this->assertCount(1, $this->serviceRequests('pay', 'POST /orders'));
    }

    public function test_an_unknown_refusal_or_outage_fails_closed_and_the_token_survives(): void
    {
        $this->signIn($this->user);
        $this->pay('POST /orders', Http::sequence()
            ->push(['error' => ['code' => 'free_rank', 'message' => 'x']], 409)
            ->push('', 500)
            ->push(['order' => PayFixtures::order()], 201));
        $token = $this->token();
        $this->checkout($token)->assertStatus(503);
        $this->checkout($token)->assertStatus(503);
        $this->checkout($token)->assertRedirect('/ranks/orders/'.PayFixtures::REF);
    }

    public function test_checkout_posts_are_limited_per_user(): void
    {
        $this->signIn($this->user);
        $this->pay('POST /orders', Http::response(['error' => ['code' => 'capacity', 'message' => 'x']], 409));
        for ($i = 0; $i < 10; $i++) {
            $this->checkout($this->token())->assertSessionHasErrors('asset');
        }
        $this->checkout($this->token())->assertSessionHasErrors('form');
        $this->assertCount(10, $this->serviceRequests('pay', 'POST /orders'));
    }

    public function test_the_order_page_is_owner_only_and_renders_the_invoice(): void
    {
        $this->signIn($this->user);
        $this->get('/ranks/orders/'.PayFixtures::REF)->assertNotFound();
        $this->get('/ranks/orders/7KQ2M9XD4HPAZR1C')->assertNotFound();
        $this->get('/ranks/orders/7kq2-m9xd-4hpa-zr1c')->assertStatus(301)->assertRedirect('/ranks/orders/'.PayFixtures::REF);
        $this->pay('GET /orders/'.PayFixtures::REF, Http::response(['order' => PayFixtures::order(['invoices' => [PayFixtures::invoice(['transfers' => [PayFixtures::transfer()]])]])]));
        $response = $this->get('/ranks/orders/'.PayFixtures::REF)->assertOk()
            ->assertViewHas('statusUrl', '/ranks/orders/'.PayFixtures::REF.'/status')
            ->assertViewHas('claims', 3)
            ->assertViewHas('remainderNetworks', []);
        $response->assertSee('22.000213')->assertSee(PayFixtures::TRON_ADDRESS)->assertHeader('Cache-Control', 'no-store, private');
        $this->assertNotNull($response->viewData('qr'));
    }

    public function test_a_stars_order_shows_its_link_and_qr_only_while_open(): void
    {
        $this->signIn($this->user);
        $this->pay('GET /orders/'.PayFixtures::REF, Http::sequence()
            ->push(['order' => PayFixtures::starsOrder()])
            ->push(['order' => PayFixtures::starsOrder(['state' => 'expired', 'seconds_left' => 0, 'settled_at' => '2026-11-03T10:00:00Z',
                'stars' => ['stars' => 2500, 'link' => null, 'link_state' => 'ready'],
                'actions' => ['cancel' => false, 'remainder' => false, 'claim' => false, 'stars_link' => false]])]));
        $this->get('/ranks/orders/'.PayFixtures::REF)->assertOk()->assertSee('https://t.me/$AbCdEfGhIjKl', false)->assertViewHas('claims', 0);
        $this->assertNull($this->get('/ranks/orders/'.PayFixtures::REF)->assertOk()->viewData('qr'));
    }

    public function test_status_json_is_uncacheable_strict_and_limited(): void
    {
        $this->signIn($this->user);
        $this->withSession([Ranks::SESSION_KEY => ['user' => $this->user->id, 'at' => CarbonImmutable::now()->getTimestamp(), 'data' => ['rank' => null]]]);
        $this->pay('GET /orders/'.PayFixtures::REF, Http::response(['order' => PayFixtures::order(['invoices' => [PayFixtures::invoice(['state' => 'confirming', 'transfers' => [PayFixtures::transfer()]])]])]));
        $this->get('/ranks/orders/'.PayFixtures::REF.'/status')->assertOk()->assertHeader('Cache-Control', 'no-store, private')
            ->assertExactJson([
                'state' => 'open',
                'seconds_left' => 1781,
                'invoice' => ['state' => 'confirming', 'confirmations' => 7, 'needed' => 19, 'seen' => 1],
                'funded_cents' => 300,
                'due_cents' => 2200,
                'final' => false,
            ]);
        $this->assertTrue(session()->has(Ranks::SESSION_KEY));
        $this->pay('GET /orders/'.PayFixtures::REF, Http::response(['order' => PayFixtures::order(['state' => 'fulfilled', 'settled_at' => '2026-11-03T09:10:00Z', 'seconds_left' => 0])]));
        $this->get('/ranks/orders/'.PayFixtures::REF.'/status')->assertOk()->assertJsonPath('final', true);
        $this->assertFalse(session()->has(Ranks::SESSION_KEY));
        for ($i = 0; $i < 118; $i++) {
            $this->get('/ranks/orders/'.PayFixtures::REF.'/status')->assertOk();
        }
        $this->get('/ranks/orders/'.PayFixtures::REF.'/status')->assertStatus(429)->assertJsonPath('error.code', 'rate_limited');
    }

    public function test_cancel_needs_confirmation_and_maps_transition_refusals(): void
    {
        $this->signIn($this->user);
        $this->post('/ranks/orders/'.PayFixtures::REF.'/cancel')->assertRedirect('/ranks/orders/'.PayFixtures::REF)->assertSessionHasErrors('confirm');
        $this->assertSame([], $this->serviceRequests('pay', 'POST /orders/'.PayFixtures::REF.'/cancel'));
        $this->pay('POST /orders/'.PayFixtures::REF.'/cancel', Http::sequence()
            ->push(['error' => ['code' => 'invalid_transition', 'message' => 'x']], 409)
            ->push(['order' => PayFixtures::order(['state' => 'cancelled', 'settled_at' => '2026-11-03T09:01:00Z', 'invoices' => [PayFixtures::invoice(['state' => 'cancelled'])]])]));
        $this->post('/ranks/orders/'.PayFixtures::REF.'/cancel', ['confirm' => '1'])->assertSessionHasErrors('confirm');
        $this->post('/ranks/orders/'.PayFixtures::REF.'/cancel', ['confirm' => '1'])->assertRedirect('/ranks/orders/'.PayFixtures::REF)->assertSessionHas('notice');
    }

    public function test_claims_are_normalised_bound_to_the_invoice_network_and_limited(): void
    {
        $this->signIn($this->user);
        $this->pay('GET /orders/'.PayFixtures::REF, Http::response(['order' => PayFixtures::order()]));
        $this->pay('POST /orders/'.PayFixtures::REF.'/claim', Http::response(['claim' => ['id' => PayFixtures::UUID_A, 'outcome' => null]], 202));
        $hex = str_repeat('AB', 32);
        $this->post('/ranks/orders/'.PayFixtures::REF.'/claim', ['network' => 'tron', 'txid' => 'not-a-hash'])->assertSessionHasErrors('txid');
        $this->post('/ranks/orders/'.PayFixtures::REF.'/claim', ['network' => 'ethereum', 'txid' => '0x'.$hex])->assertSessionHasErrors('txid');
        for ($i = 0; $i < 3; $i++) {
            $this->post('/ranks/orders/'.PayFixtures::REF.'/claim', ['network' => 'tron', 'txid' => ' '.$hex])->assertSessionHas('notice');
        }
        $this->post('/ranks/orders/'.PayFixtures::REF.'/claim', ['network' => 'tron', 'txid' => $hex])->assertSessionHasErrors('txid');
        $claims = $this->serviceRequests('pay', 'POST /orders/'.PayFixtures::REF.'/claim');
        $this->assertCount(3, $claims);
        $this->assertSame(['network' => 'tron', 'txid' => mb_strtolower($hex)], self::bodyOf($claims[0]));
        $this->get('/ranks/orders/'.PayFixtures::REF)->assertViewHas('claims', 0);
    }

    public function test_remainder_and_stars_link_retries_reach_pay_with_closed_values(): void
    {
        $this->signIn($this->user);
        $underpaid = PayFixtures::order(['state' => 'underpaid', 'funded' => 2440, 'due' => 60, 'seconds_left' => 0,
            'actions' => ['cancel' => false, 'remainder' => true, 'claim' => false, 'stars_link' => false]]);
        $this->pay('GET /orders/'.PayFixtures::REF, Http::response(['order' => $underpaid]));
        $this->get('/ranks/orders/'.PayFixtures::REF)->assertOk()->assertViewHas('remainderNetworks', [['code' => 'tron', 'name' => 'TRON', 'assets' => ['TRX', 'USDT']]]);
        $this->pay('POST /orders/'.PayFixtures::REF.'/remainder', Http::sequence()
            ->push(['error' => ['code' => 'order_expired', 'message' => 'x']], 409)
            ->push(['order' => $underpaid]));
        $this->post('/ranks/orders/'.PayFixtures::REF.'/remainder', ['network' => 'tron', 'asset' => 'BTC'])->assertSessionHasErrors('asset');
        $this->post('/ranks/orders/'.PayFixtures::REF.'/remainder', ['network' => 'tron', 'asset' => 'USDT'])->assertSessionHasErrors('network');
        $this->post('/ranks/orders/'.PayFixtures::REF.'/remainder', ['network' => 'tron', 'asset' => 'USDT'])->assertSessionHas('notice');
        $this->assertSame(['network' => 'tron', 'asset' => 'USDT'], self::bodyOf($this->serviceRequests('pay', 'POST /orders/'.PayFixtures::REF.'/remainder')[0]));

        $this->pay('POST /orders/'.PayFixtures::REF.'/stars-link', Http::response(['error' => ['code' => 'stars_disabled', 'message' => 'x']], 409));
        $this->post('/ranks/orders/'.PayFixtures::REF.'/stars-link')->assertRedirect('/ranks/orders/'.PayFixtures::REF)->assertSessionHas('notice.type', 'error');
        $this->assertSame('{}', $this->serviceRequests('pay', 'POST /orders/'.PayFixtures::REF.'/stars-link')[0]->body());
    }

    public function test_only_the_anonymous_catalog_is_cached_and_it_can_be_dropped(): void
    {
        $this->pay('GET /catalog', Http::sequence()
            ->push(PayFixtures::catalog([], false))
            ->push(PayFixtures::catalog([], true))
            ->push(PayFixtures::catalog([], false)));
        $pay = $this->app->make(PayClient::class);
        $anonymous = Actor::anonymous('127.0.0.1');
        $this->assertNull($pay->catalog($anonymous)->account);
        $this->assertNull($pay->catalog($anonymous)->account);
        $this->assertSame(300, $pay->catalog(Actor::user($this->user->id, 'user', 'alice_01', '127.0.0.1'))->account?->creditCents);
        $pay->forgetCatalog();
        $this->assertNull($pay->catalog($anonymous)->account);
        $this->assertCount(3, $this->serviceRequests('pay', 'GET /catalog'));
    }
}

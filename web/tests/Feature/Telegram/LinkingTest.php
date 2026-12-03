<?php

declare(strict_types=1);

namespace Tests\Feature\Telegram;

use App\Http\Controllers\Account\TelegramController;
use App\Models\User;
use App\Support\Http\Secrets;
use App\Support\Qr\QrRender;
use Carbon\CarbonImmutable;
use Illuminate\Foundation\Testing\RefreshDatabase;
use Illuminate\Support\Facades\Http;
use Tests\Feature\Account\Concerns\UsesAccounts;
use Tests\Support\PayFixtures;
use Tests\TestCase;

final class LinkingTest extends TestCase
{
    use RefreshDatabase;
    use UsesAccounts;

    private User $user;

    private string $deepLink;

    protected function setUp(): void
    {
        parent::setUp();
        $this->user = $this->makeUser('alice_01');
        $this->deepLink = 'https://t.me/doxlandnet_bot?start=lk_'.str_repeat('Q', 43);
    }

    public function test_the_page_shows_the_link_state_of_the_account_only(): void
    {
        $this->get('/account/telegram')->assertRedirect('/login/back/account/telegram');
        $this->signIn($this->user);
        $this->tg('GET /links/'.$this->user->id, Http::response(PayFixtures::link()));
        $this->get('/account/telegram')->assertOk()->assertSee('@alice_tg')->assertViewHas('pending', null)
            ->assertViewHas('stateUrl', '/account/telegram/state')->assertViewHas('widgetUrl', null);
        [$request] = $this->serviceRequests('tg', 'GET /links/'.$this->user->id);
        $this->assertTrue(self::signedFor($request, 'tg'));
        $this->assertSame('-', $request->header('X-Doxland-Client-Ip')[0]);
    }

    public function test_a_telegram_outage_names_the_telegram_service_on_the_unavailable_page(): void
    {
        $this->signIn($this->user);
        $this->tg('GET /links/'.$this->user->id, Http::response('', 500));
        $this->get('/account/telegram')->assertStatus(503)->assertSee($this->t('common.errors.codes.telegram_unavailable'));
    }

    public function test_issuing_a_link_needs_a_fresh_password_and_shows_the_deep_link_once(): void
    {
        $this->signIn($this->user, true, false);
        $this->post('/account/telegram/link')->assertRedirect('/account/reauth');
        $this->assertSame([], $this->serviceRequests('tg', 'POST /links/tokens'));

        $this->signIn($this->user);
        $this->tg('POST /links/tokens', Http::response(['deep_link' => $this->deepLink, 'expires_at' => '2026-11-03T09:10:00Z', 'seconds_left' => 600], 201));
        $this->post('/account/telegram/link')->assertRedirect('/account/telegram');
        [$request] = $this->serviceRequests('tg', 'POST /links/tokens');
        $this->assertSame('{}', $request->body());
        $this->assertSame('user:'.$this->user->id.':user', $request->header('X-Doxland-Actor')[0]);
        $response = $this->get('/account/telegram')->assertOk()->assertHeader(Secrets::HEADER, 'no')->assertHeader('Cache-Control', 'no-store, private');
        $pending = $response->viewData('pending');
        $this->assertIsArray($pending);
        $this->assertSame($this->deepLink, $pending['deepLink']);
        $this->assertGreaterThan(590, $pending['secondsLeft']);
        $this->assertInstanceOf(QrRender::class, $pending['qr']);
        $this->get('/account/telegram')->assertOk()->assertViewHas('pending', null)->assertDontSee($this->deepLink, false)->assertHeaderMissing(Secrets::HEADER);
    }

    public function test_expired_or_forged_flashes_are_ignored(): void
    {
        $this->assertNull(TelegramController::pending(['deep_link' => $this->deepLink, 'expires_at' => CarbonImmutable::now()->getTimestamp() - 1]));
        $this->assertNull(TelegramController::pending(['deep_link' => 'https://evil.example/?start=lk_'.str_repeat('Q', 43), 'expires_at' => CarbonImmutable::now()->getTimestamp() + 60]));
        $this->assertNull(TelegramController::pending('x'));
        $this->assertSame(600, TelegramController::pending(['deep_link' => $this->deepLink, 'expires_at' => CarbonImmutable::now()->getTimestamp() + 900])['secondsLeft'] ?? null);
    }

    public function test_link_refusals_and_the_hourly_limit(): void
    {
        $this->signIn($this->user);
        $this->tg('POST /links/tokens', Http::sequence()
            ->push(['error' => ['code' => 'already_linked', 'message' => 'x']], 409)
            ->push(['error' => ['code' => 'rate_limited', 'message' => 'x', 'retry_after' => 60]], 429)
            ->whenEmpty(Http::response(['error' => ['code' => 'rate_limited', 'message' => 'x']], 429)));
        $this->post('/account/telegram/link')->assertRedirect('/account/telegram')->assertSessionHas('notice.type', 'error');
        $this->post('/account/telegram/link')->assertSessionHas('notice.type', 'error');
        for ($i = 0; $i < 8; $i++) {
            $this->post('/account/telegram/link');
        }
        $this->post('/account/telegram/link')->assertSessionHas('notice.type', 'error');
        $this->assertCount(10, $this->serviceRequests('tg', 'POST /links/tokens'));
    }

    public function test_state_json_polls_are_uncacheable_and_limited(): void
    {
        $this->signIn($this->user);
        $this->tg('GET /links/'.$this->user->id, Http::response(PayFixtures::link()));
        $this->get('/account/telegram/state')->assertOk()->assertExactJson(['linked' => true])->assertHeader('Cache-Control', 'no-store, private');
        for ($i = 0; $i < 59; $i++) {
            $this->get('/account/telegram/state')->assertOk();
        }
        $this->get('/account/telegram/state')->assertStatus(429)->assertJsonPath('error.code', 'rate_limited');
    }

    public function test_unlink_and_visibility_name_only_the_own_account(): void
    {
        $this->signIn($this->user);
        $this->post('/account/telegram/unlink')->assertSessionHasErrors('confirm');
        $this->tg('POST /links/'.$this->user->id.'/unlink', Http::sequence()->push('', 204)->push(['error' => ['code' => 'not_found', 'message' => 'x']], 404));
        $this->post('/account/telegram/unlink', ['confirm' => '1'])->assertRedirect('/account/telegram')->assertSessionHas('notice.type', 'ok');
        $this->post('/account/telegram/unlink', ['confirm' => '1'])->assertSessionHasErrors('confirm');
        $this->assertSame(['reason' => null], self::bodyOf($this->serviceRequests('tg', 'POST /links/'.$this->user->id.'/unlink')[0]));

        $this->post('/account/telegram/visibility', ['hidden' => 'yes'])->assertSessionHasErrors('hidden');
        $this->tg('POST /links/'.$this->user->id.'/visibility', Http::response(PayFixtures::link(['hidden' => true, 'handle_shown' => false])));
        $this->post('/account/telegram/visibility', ['hidden' => '1'])->assertSessionHas('notice.type', 'ok');
        $this->assertSame(['hidden' => true], self::bodyOf($this->serviceRequests('tg', 'POST /links/'.$this->user->id.'/visibility')[0]));
    }

    public function test_the_widget_is_absent_unless_switched_on(): void
    {
        $this->signIn($this->user);
        $this->get('/account/telegram/widget')->assertNotFound();
        $this->post('/account/telegram/widget', ['tg_id' => '1'])->assertNotFound();
        config(['doxland.tg.login_widget' => true, 'doxland.tg.bot_id' => '7712345678']);
        $this->get('/account/telegram/widget')->assertOk()->assertViewHas('action', '/account/telegram/widget');
        $this->assertSame(
            'https://oauth.telegram.org/auth?bot_id=7712345678&origin=http%3A%2F%2F127.0.0.1&return_to=http%3A%2F%2F127.0.0.1%2Faccount%2Ftelegram%2Fwidget',
            TelegramController::widgetUrl(),
        );
        config(['doxland.tg.bot_id' => '12x']);
        $this->assertNull(TelegramController::widgetUrl());
    }

    public function test_widget_fields_are_bounded_and_forwarded_only_behind_reauth(): void
    {
        config(['doxland.tg.login_widget' => true, 'doxland.tg.bot_id' => '7712345678']);
        $fields = ['tg_id' => '424242', 'tg_auth_date' => '1793700000', 'tg_hash' => str_repeat('a', 64), 'tg_username' => 'alice_tg', 'tg_first_name' => ' Alice '];
        $this->signIn($this->user, true, false);
        $this->post('/account/telegram/widget', $fields)->assertRedirect('/account/reauth');

        $this->signIn($this->user);
        $this->post('/account/telegram/widget', ['tg_id' => '424242'] + $fields + ['tg_Bad' => 'x'])->assertSessionHas('notice.type', 'error');
        $this->post('/account/telegram/widget', array_merge($fields, ['tg_hash' => 'zz']))->assertSessionHas('notice.type', 'error');
        $many = $fields;
        for ($i = 0; $i < 7; $i++) {
            $many['tg_extra_'.str_repeat('x', $i + 1)] = 'v';
        }
        $this->post('/account/telegram/widget', $many)->assertSessionHas('notice.type', 'error');
        $this->assertSame([], $this->serviceRequests('tg', 'POST /links/widget'));

        $this->tg('POST /links/widget', Http::sequence()
            ->push(['error' => ['code' => 'widget_invalid', 'message' => 'x']], 422)
            ->push(PayFixtures::link(['method' => 'widget', 'handle_shown' => false])));
        $this->post('/account/telegram/widget', $fields)->assertSessionHas('notice.type', 'error');
        $this->post('/account/telegram/widget', $fields + ['_ignored' => 'x'])->assertSessionHas('notice.type', 'ok');
        $sent = $this->serviceRequests('tg', 'POST /links/widget');
        $this->assertSame(['fields' => ['auth_date' => '1793700000', 'first_name' => ' Alice ', 'hash' => str_repeat('a', 64), 'id' => '424242', 'username' => 'alice_tg']], self::bodyOf($sent[1]));
    }

    public function test_widget_field_parsing_refuses_control_characters_and_missing_members(): void
    {
        $base = ['tg_id' => '1', 'tg_auth_date' => '1793700000', 'tg_hash' => str_repeat('0', 64)];
        $this->assertNotNull(TelegramController::widgetFields($base));
        $this->assertNull(TelegramController::widgetFields(array_diff_key($base, ['tg_hash' => 1])));
        $this->assertNull(TelegramController::widgetFields($base + ['tg_last_name' => "a\nb"]));
        $this->assertNull(TelegramController::widgetFields($base + ['tg_photo_url' => str_repeat('x', 513)]));
        $this->assertNull(TelegramController::widgetFields(['tg_id' => '01'] + $base));
        $this->assertNull(TelegramController::widgetFields($base + ['tg_x' => ['nested']]));
    }
}

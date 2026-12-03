<?php

declare(strict_types=1);

namespace Tests\Feature\Account;

use App\Auth\Authenticator;
use App\Auth\TwoFactor;
use App\Auth\WebAuthn\PasskeyStore;
use App\Models\User;
use Carbon\CarbonImmutable;
use Illuminate\Foundation\Testing\RefreshDatabase;
use Illuminate\Http\Client\Request as ClientRequest;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\HtmlString;
use Illuminate\Testing\TestResponse;
use Symfony\Component\HttpFoundation\Response;
use Tests\Feature\Account\Concerns\UsesAccounts;
use Tests\Support\SyntheticAuthenticator;
use Tests\TestCase;

final class PasskeyFlowTest extends TestCase
{
    use RefreshDatabase;
    use UsesAccounts;

    protected function setUp(): void
    {
        parent::setUp();
        config(['app.url' => 'http://localhost:21080']);
        Http::fake([
            self::CORE.'/stats' => Http::response(['active_pastes' => 1, 'pastes_last_24h' => 1]),
            self::CORE.'/account/api-keys' => Http::response(['items' => []]),
        ]);
    }

    public function test_an_ip_literal_origin_disables_every_passkey_route(): void
    {
        config(['app.url' => 'http://127.0.0.1:21080']);
        $user = $this->makeUser();
        $this->assertNull($this->get('/login')->assertOk()->viewData('passkeyOptions'));
        $this->post('/login/passkey', ['passkey_response' => '{}'])->assertNotFound();
        $this->post('/login/2fa/passkey', ['passkey_response' => '{}'])->assertNotFound();
        $this->signIn($user);
        $this->get('/account/passkeys')->assertNotFound();
        $this->post('/account/passkeys', ['name' => 'x', 'passkey_response' => '{}'])->assertNotFound();
        $this->post('/account/reauth/passkey', ['passkey_response' => '{}'])->assertNotFound();
        $this->assertNull($this->get('/account/reauth')->assertOk()->viewData('passkeyOptions'));
    }

    public function test_registering_the_first_passkey_turns_two_factor_on_with_recovery_codes(): void
    {
        $user = $this->makeUser();
        $this->signIn($user);
        $options = $this->island($this->get('/account/passkeys')->assertOk(), 'passkeyOptions');
        $this->assertSame('localhost', data_get($options, 'rp.id'));
        $this->assertSame([-8, -7, -257], data_get($options, 'pubKeyCredParams.*.alg'));
        $this->assertSame('none', $options['attestation']);
        $this->assertSame('required', data_get($options, 'authenticatorSelection.userVerification'));
        $this->assertSame(['credProps' => true], $options['extensions']);
        $this->assertMatchesRegularExpression('/\A[A-Za-z0-9_-]{43}\z/', $this->challengeOf(['challenge' => data_get($options, 'user.id')]));

        $device = new SyntheticAuthenticator;
        $this->post('/account/passkeys', ['name' => 'laptop', 'passwordless' => '1', 'passkey_response' => $device->registration($this->challengeOf($options), [], null, [], true)])
            ->assertStatus(303)->assertRedirect('/account/passkeys')->assertSessionHas('doxland.recovery_codes');
        $this->assertTrue(app(TwoFactor::class)->isOn($user));
        $this->assertSame(10, app(TwoFactor::class)->remainingRecoveryCodes($user));

        $second = $this->island($this->get('/account/passkeys')->assertOk(), 'passkeyOptions');
        $this->assertCount(1, $this->listOf($second, 'excludeCredentials'));
        $this->post('/account/passkeys', ['name' => 'phone', 'passkey_response' => (new SyntheticAuthenticator)->registration($this->challengeOf($second))])
            ->assertStatus(303);
        $this->assertSame($this->t('account.two_factor.code_invalid'), $this->errorFor('code'));
        $this->assertSame(1, app(PasskeyStore::class)->count($user));
    }

    public function test_registration_needs_a_recent_password_and_a_valid_name(): void
    {
        $user = $this->makeUser();
        $this->signIn($user, true, false);
        $this->post('/account/passkeys', ['name' => 'x', 'passkey_response' => '{}'])->assertRedirect('/account/reauth');
        $this->signIn($user);
        $this->post('/account/passkeys', ['name' => "bad\u{202E}name", 'passkey_response' => '{}'])->assertRedirect('/account/passkeys');
        $this->assertNotNull($this->errorFor('name'));
        $this->post('/account/passkeys', ['name' => 'ok', 'passkey_response' => '{"id":1}'])->assertRedirect('/account/passkeys');
        $this->assertSame($this->t('account.passkeys.errors.failed'), $this->errorFor('passkey'));
    }

    public function test_passwordless_login_counts_as_a_second_factor(): void
    {
        $user = $this->makeUser('staff_one', 'moderator');
        $device = $this->enrol($user, true);
        $this->flushSession();
        $this->app['auth']->guard('web')->logout();

        $options = $this->island($this->get('/login')->assertOk(), 'passkeyOptions');
        $this->assertSame([], $this->listOf($options, 'allowCredentials'));
        $this->post('/login/passkey', ['passkey_response' => $device->assertion($this->challengeOf($options), app(PasskeyStore::class)->handle($user))])
            ->assertStatus(303);
        $this->assertAuthenticatedAs($user);
        $this->assertIsInt(session(Authenticator::SECOND_FACTOR_AT));
        $this->assertIsInt(session(Authenticator::REAUTH_AT));
        $this->assertContains('passkey_success', $this->dbColumn('SELECT outcome FROM login_attempts'));
    }

    public function test_failed_passkey_logins_spend_the_login_budget_and_the_username_lockout(): void
    {
        $user = $this->makeUser();
        $device = $this->enrol($user, true);
        $this->flushSession();
        $this->app['auth']->guard('web')->logout();
        for ($i = 0; $i < 10; $i++) {
            $options = $this->island($this->get('/login'), 'passkeyOptions');
            $this->post('/login/passkey', ['passkey_response' => $device->assertion($this->challengeOf($options), app(PasskeyStore::class)->handle($user), [], null, [], $device->sign('nope'))]);
        }
        $this->assertGuest();
        $options = $this->island($this->get('/login'), 'passkeyOptions');
        $this->post('/login/passkey', ['passkey_response' => $device->assertion($this->challengeOf($options), app(PasskeyStore::class)->handle($user))])->assertRedirect('/login');
        $this->assertGuest();
        $this->assertContains('passkey_failed', $this->dbColumn('SELECT outcome FROM login_attempts'));
        $this->assertContains('throttled', $this->dbColumn('SELECT outcome FROM login_attempts'));
    }

    public function test_a_passkey_completes_the_pending_second_factor(): void
    {
        $user = $this->makeUser();
        $device = $this->enrol($user, false);
        $this->flushSession();
        $this->app['auth']->guard('web')->logout();
        $this->post('/login', ['username' => 'alice_01', 'password_proof' => self::proof()])->assertRedirect('/login/2fa');
        $page = $this->get('/login/2fa')->assertOk();
        $this->assertFalse($page->viewData('hasTotp'));
        $options = $this->island($page, 'passkeyOptions');
        $this->assertCount(1, $this->listOf($options, 'allowCredentials'));
        $this->post('/login/2fa/passkey', ['passkey_response' => $device->assertion($this->challengeOf($options), null)])->assertStatus(303);
        $this->assertAuthenticatedAs($user);
        $this->assertContains('second_factor_passkey', $this->dbColumn('SELECT outcome FROM login_attempts'));
    }

    public function test_a_suspended_passkey_cannot_complete_the_second_factor(): void
    {
        $user = $this->makeUser();
        $device = $this->enrol($user, false);
        $this->enableTotp($user);
        $this->flushSession();
        $this->app['auth']->guard('web')->logout();
        $this->post('/login', ['username' => 'alice_01', 'password_proof' => self::proof()]);
        $options = $this->island($this->get('/login/2fa'), 'passkeyOptions');
        $passkey = app(PasskeyStore::class)->forUser($user)[0];
        $this->dbValue('UPDATE user_passkeys SET sign_count = 9 WHERE id = ? RETURNING 1', [$passkey->id]);
        $this->post('/login/2fa/passkey', ['passkey_response' => $device->assertion($this->challengeOf($options), null)])->assertRedirect('/login/2fa');
        $this->assertGuest();
        $this->assertSame($this->t('validation.codes.passkey_suspended'), $this->errorFor('passkey'));
        $this->assertContains('passkey_suspended', $this->dbColumn('SELECT outcome FROM login_attempts'));
    }

    public function test_reauthentication_with_a_passkey(): void
    {
        $user = $this->makeUser();
        $device = $this->enrol($user, false);
        $this->travelTo(CarbonImmutable::now()->addSeconds(Authenticator::REAUTH_TTL + 5));
        $this->get('/account/password')->assertRedirect('/account/reauth');
        $options = $this->island($this->get('/account/reauth')->assertOk(), 'passkeyOptions');
        $this->post('/account/reauth/passkey', ['passkey_response' => $device->assertion($this->challengeOf($options), null)])->assertStatus(303)->assertRedirect('/account/password');
        $this->get('/account/password')->assertOk();
    }

    public function test_staff_keep_their_last_second_factor(): void
    {
        $mod = $this->makeUser('mod_one', 'moderator');
        $this->enrol($mod, false);
        $passkey = app(PasskeyStore::class)->forUser($mod)[0];
        $page = $this->get('/account/passkeys')->assertOk();
        $this->assertSame([false], $page->viewData('removable'));
        $this->post('/account/passkeys/'.$passkey->id.'/delete', ['confirm' => '1'])->assertRedirect('/account/passkeys');
        $this->assertSame($this->t('account.passkeys.staff_last_factor'), $this->errorFor('passkey'));
        $this->assertSame(1, app(PasskeyStore::class)->count($mod));

        $secret = $this->enableTotp($mod);
        $this->post('/account/passkeys/'.$passkey->id.'/delete', ['confirm' => '1', 'code' => $this->totpCode($secret)])->assertRedirect('/account/passkeys');
        $this->assertSame(0, app(PasskeyStore::class)->count($mod));
    }

    public function test_staff_may_turn_totp_off_when_a_passkey_remains(): void
    {
        $mod = $this->makeUser('mod_one', 'moderator');
        $secret = $this->enableTotp($mod);
        $this->signIn($mod);
        $this->post('/account/2fa/disable', ['code' => $this->totpCode($secret)])->assertRedirect('/account/2fa');
        $this->assertSame($this->t('account.two_factor.staff_cannot_disable'), $this->errorFor('code'));
        $this->travel(31)->seconds();
        $device = $this->enrol($mod, false, $this->totpCode($secret));
        $options = $this->island($this->get('/account/2fa')->assertOk(), 'stepupOptions');
        $this->post('/account/2fa/disable', ['stepup_response' => $device->assertion($this->challengeOf($options), null)])->assertRedirect('/account/2fa');
        $this->assertFalse(app(TwoFactor::class)->hasTotp($mod));
        $this->assertTrue(app(TwoFactor::class)->isOn($mod));
        $this->assertSame([], $this->dbColumn('SELECT user_id::text FROM user_totp'));
    }

    public function test_step_up_takes_exactly_one_factor(): void
    {
        $user = $this->makeUser();
        $device = $this->enrol($user, false);
        $secret = $this->enableTotp($user);
        $options = $this->island($this->get('/account/api-keys')->assertOk(), 'stepupOptions');
        $this->post('/account/api-keys', ['name' => 'ci', 'code' => $this->totpCode($secret), 'stepup_response' => $device->assertion($this->challengeOf($options), null)])->assertRedirect('/account/api-keys');
        $this->assertNotNull($this->errorFor('code'));
        Http::assertNotSent(static fn (ClientRequest $request): bool => $request->method() === 'POST');
    }

    public function test_rename_and_passwordless_toggle_are_scoped_to_the_owner(): void
    {
        $alice = $this->makeUser();
        $this->enrol($alice, false);
        $passkey = app(PasskeyStore::class)->forUser($alice)[0];
        $this->post('/account/passkeys/'.$passkey->id.'/rename', ['name' => 'work key'])->assertRedirect('/account/passkeys');
        $this->assertSame('work key', app(PasskeyStore::class)->forUser($alice)[0]->name);
        $this->post('/account/passkeys/'.$passkey->id.'/passwordless', ['passwordless' => '1'])->assertRedirect('/account/passkeys');
        $this->assertFalse(app(PasskeyStore::class)->forUser($alice)[0]->passwordless);

        $bob = $this->makeUser('bob_02');
        $this->signIn($bob);
        $this->post('/account/passkeys/'.$passkey->id.'/rename', ['name' => 'stolen'])->assertNotFound();
        $this->post('/account/passkeys/'.$passkey->id.'/passwordless', ['passwordless' => '0'])->assertNotFound();
        $this->post('/account/passkeys/'.$passkey->id.'/delete', ['confirm' => '1'])->assertNotFound();
        $this->assertSame('work key', app(PasskeyStore::class)->forUser($alice)[0]->name);
    }

    private function enrol(User $user, bool $passwordless, ?string $code = null): SyntheticAuthenticator
    {
        $this->signIn($user);
        $options = $this->island($this->get('/account/passkeys')->assertOk(), 'passkeyOptions');
        $device = new SyntheticAuthenticator;
        $fields = ['name' => 'device', 'passkey_response' => $device->registration($this->challengeOf($options), [], null, [], $passwordless ? true : null)];
        if ($code !== null) {
            $fields['code'] = $code;
        }
        if ($passwordless) {
            $fields['passwordless'] = '1';
        }
        $this->post('/account/passkeys', $fields)->assertStatus(303);
        $this->assertSame(1, app(PasskeyStore::class)->count($user));

        return $device;
    }

    /**
     * @param  TestResponse<Response>  $response
     * @return array<string, mixed>
     */
    private function island(TestResponse $response, string $name): array
    {
        $island = $response->viewData($name);
        $this->assertInstanceOf(HtmlString::class, $island);
        $decoded = json_decode($island->toHtml(), true, 16, JSON_THROW_ON_ERROR);
        $this->assertIsArray($decoded);
        $options = [];
        foreach ($decoded as $key => $value) {
            $this->assertIsString($key);
            $options[$key] = $value;
        }

        return $options;
    }

    /** @param array<string, mixed> $options */
    private function challengeOf(array $options): string
    {
        $challenge = $options['challenge'] ?? null;
        $this->assertIsString($challenge);

        return $challenge;
    }

    /**
     * @param  array<string, mixed>  $options
     * @return array<array-key, mixed>
     */
    private function listOf(array $options, string $key): array
    {
        $value = $options[$key] ?? null;
        $this->assertIsArray($value);

        return $value;
    }
}

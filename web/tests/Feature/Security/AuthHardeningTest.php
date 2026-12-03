<?php

declare(strict_types=1);

namespace Tests\Feature\Security;

use App\Auth\Authenticator;
use App\Auth\PasswordHasher;
use App\Auth\UsernamePolicy;
use App\Core\MisconfiguredService;
use App\Http\Controllers\Account\TwoFactorController;
use App\Providers\AppServiceProvider;
use Carbon\CarbonImmutable;
use Illuminate\Cache\RateLimiter;
use Illuminate\Cache\Repository;
use Illuminate\Foundation\Testing\RefreshDatabase;
use Illuminate\Http\Client\Request as ClientRequest;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\Facades\Route;
use Tests\Feature\Account\Concerns\UsesAccounts;
use Tests\Support\RacingArrayStore;
use Tests\TestCase;

final class AuthHardeningTest extends TestCase
{
    use RefreshDatabase;
    use UsesAccounts;

    protected function setUp(): void
    {
        parent::setUp();
        Http::fake([self::CORE.'/stats' => Http::response(['active_pastes' => 1, 'pastes_last_24h' => 1])]);
    }

    public function test_login_attempts_that_race_past_the_check_still_count_against_the_username_budget(): void
    {
        $this->makeUser();
        $this->raceOn('login-username', 10);
        $this->post('/login', ['username' => 'alice_01', 'password_proof' => self::proof()])->assertStatus(303)->assertRedirect('/login');
        $this->assertGuest();
        $this->assertSame($this->t('account.login.throttled', ['minutes' => 15]), $this->errorFor('login'));
        $this->assertSame(['throttled'], $this->outcomes());
    }

    public function test_login_attempts_that_race_past_the_check_still_count_against_the_address_budget(): void
    {
        $this->makeUser();
        $this->raceOn('login-ip', 20);
        $this->post('/login', ['username' => 'alice_01', 'password_proof' => self::proof()])->assertRedirect('/login');
        $this->assertGuest();
        $this->assertSame(['throttled'], $this->outcomes());
    }

    public function test_second_factor_codes_that_race_past_the_check_are_refused(): void
    {
        $user = $this->makeUser();
        $secret = $this->enableTotp($user);
        $this->post('/login', ['username' => 'alice_01', 'password_proof' => self::proof()])->assertRedirect('/login/2fa');
        $this->raceOn('login-2fa', 5);
        $this->post('/login/2fa', ['code' => $this->totpCode($secret)])->assertRedirect('/login');
        $this->assertGuest();
        $this->assertNull(session(Authenticator::PENDING));
        $this->assertNull(DB::table('user_totp')->where('user_id', $user->id)->value('last_used_step'));
    }

    public function test_reauthentication_attempts_that_race_past_the_check_are_refused(): void
    {
        $this->signIn($this->makeUser(), true, false);
        $this->raceOn('reauth', 5);
        $this->post('/account/reauth', ['password_proof' => self::proof()])->assertRedirect('/account/reauth');
        $this->assertStringContainsString('min', (string) $this->errorFor('password'));
        $this->assertNull(session(Authenticator::REAUTH_AT));
    }

    public function test_registrations_that_race_past_the_check_are_refused(): void
    {
        $this->raceOn('register-nopow', 2);
        $this->post('/register', ['username' => 'new_user', 'password_proof' => self::proof(), 'vault_wrap' => self::vaultWrap(), 'no_reset' => '1'])->assertRedirect('/register');
        $this->assertGuest();
        $this->assertSame(0, DB::table('users')->count());
    }

    public function test_password_changes_that_race_past_the_check_are_refused(): void
    {
        $user = $this->makeUser();
        $this->signIn($user);
        $this->raceOn('password-change', 5);
        $this->post('/account/password', [
            'current_password_proof' => self::proof(),
            'new_password_proof' => self::proof('marmalade-cosmos-4417'),
            'vault_wrap' => self::vaultWrap('marmalade-cosmos-4417'),
        ])->assertRedirect('/account/password');
        $this->assertSame(1, $user->refresh()->vault_v);
    }

    public function test_language_switches_that_race_past_the_check_are_refused(): void
    {
        $this->raceOn('language:', 30);
        $this->post('/language', ['locale' => 'tr', 'return_to' => '/'])->assertStatus(429)->assertCookieMissing('doxland_locale');
    }

    public function test_turning_two_factor_off_shares_the_per_user_code_budget(): void
    {
        $user = $this->makeUser();
        $secret = $this->enableTotp($user);
        $this->signIn($user);
        $good = $this->totpCode($secret);
        $wrong = $good === '000000' ? '111111' : '000000';
        for ($i = 0; $i < 5; $i++) {
            $this->post('/account/2fa/disable', ['code' => $wrong])->assertRedirect('/account/2fa');
            $this->assertSame($this->t('account.two_factor.code_invalid'), $this->errorFor('code'));
        }
        $this->post('/account/2fa/disable', ['code' => $good])->assertRedirect('/account/2fa');
        $this->assertStringContainsString('too many codes', (string) $this->errorFor('code'));
        $this->assertSame(1, DB::table('user_totp')->where('user_id', $user->id)->count());
    }

    public function test_the_code_budget_spent_on_the_account_page_also_closes_the_sign_in_step(): void
    {
        $user = $this->makeUser();
        $secret = $this->enableTotp($user);
        $this->signIn($user);
        $good = $this->totpCode($secret);
        $wrong = $good === '000000' ? '111111' : '000000';
        for ($i = 0; $i < 5; $i++) {
            $this->post('/account/2fa/disable', ['code' => $wrong]);
        }
        $this->post('/logout');
        $this->post('/login', ['username' => 'alice_01', 'password_proof' => self::proof()])->assertRedirect('/login/2fa');
        $this->post('/login/2fa', ['code' => $good])->assertRedirect('/login');
        $this->assertGuest();
    }

    public function test_new_recovery_codes_need_a_current_second_factor(): void
    {
        $user = $this->makeUser();
        $secret = $this->enableTotp($user);
        $this->signIn($user);
        $good = $this->totpCode($secret);
        $wrong = $good === '000000' ? '111111' : '000000';
        $this->post('/account/2fa/recovery-codes')->assertRedirect('/account/2fa');
        $this->assertSame($this->t('account.two_factor.code_invalid'), $this->errorFor('code'));
        $this->post('/account/2fa/recovery-codes', ['code' => $wrong])->assertRedirect('/account/2fa');
        $this->assertSame(0, DB::table('user_recovery_codes')->where('user_id', $user->id)->count());
        $this->assertSame([], $this->flashedCodes());

        $this->post('/account/2fa/recovery-codes', ['code' => $good])->assertRedirect('/account/2fa');
        $this->assertSame(10, DB::table('user_recovery_codes')->where('user_id', $user->id)->count());
        $this->assertCount(10, $this->flashedCodes());
    }

    public function test_the_recovery_code_page_offers_a_code_field(): void
    {
        $user = $this->makeUser();
        $this->enableTotp($user);
        $this->signIn($user);
        $this->get('/account/2fa')->assertOk()->assertSee('id="recovery-code" name="code"', false);
    }

    public function test_new_recovery_codes_are_throttled_like_every_code_check(): void
    {
        $user = $this->makeUser();
        $secret = $this->enableTotp($user);
        $this->signIn($user);
        $good = $this->totpCode($secret);
        $wrong = $good === '000000' ? '111111' : '000000';
        for ($i = 0; $i < 5; $i++) {
            $this->post('/account/2fa/recovery-codes', ['code' => $wrong]);
        }
        $this->post('/account/2fa/recovery-codes', ['code' => $good])->assertRedirect('/account/2fa');
        $this->assertStringContainsString('too many codes', (string) $this->errorFor('code'));
        $this->assertSame(0, DB::table('user_recovery_codes')->where('user_id', $user->id)->count());
    }

    public function test_api_keys_of_two_factor_accounts_need_a_current_code(): void
    {
        $user = $this->makeUser();
        $secret = $this->enableTotp($user);
        Http::fake([
            self::CORE.'/account/api-keys' => Http::sequence()
                ->push(['items' => []])
                ->push(['api_key' => ['id' => '0199a2e0-1c3d-7e5f-8a9b-0c1d2e3f4a5b', 'name' => 'laptop', 'prefix' => 'doxland_AbCd', 'created_at' => '2026-10-31T09:00:00Z', 'last_used_at' => null], 'key' => 'doxland_AbCdEfGhIjKlMnOpQrStUvWxYz012345'], 201)
                ->push(['items' => []]),
        ]);
        $this->signIn($user);
        $this->get('/account/api-keys')->assertOk()->assertSee('id="api-key-code" name="code"', false);
        $this->post('/account/api-keys', ['name' => 'laptop'])->assertRedirect('/account/api-keys');
        $this->assertSame($this->t('account.two_factor.code_invalid'), $this->errorFor('code'));
        Http::assertNotSent(static fn (ClientRequest $request): bool => $request->method() === 'POST' && str_ends_with($request->url(), '/account/api-keys'));

        $this->post('/account/api-keys', ['name' => 'laptop', 'code' => $this->totpCode($secret)])->assertRedirect('/account/api-keys');
        $this->assertNull($this->errorFor('code'));
        Http::assertSent(static fn (ClientRequest $request): bool => $request->method() === 'POST' && str_ends_with($request->url(), '/account/api-keys'));
    }

    public function test_accepted_step_up_codes_leave_the_code_budget_for_the_next_action(): void
    {
        $user = $this->makeUser();
        $secret = $this->enableTotp($user);
        Http::fake([self::CORE.'/account/api-keys' => Http::response(['api_key' => ['id' => '0199a2e0-1c3d-7e5f-8a9b-0c1d2e3f4a5b', 'name' => 'laptop', 'prefix' => 'doxland_AbCd',
            'created_at' => '2026-10-31T09:00:00Z', 'last_used_at' => null], 'key' => 'doxland_AbCdEfGhIjKlMnOpQrStUvWxYz012345'], 201)]);
        $this->signIn($user);
        $start = CarbonImmutable::now();
        for ($i = 0; $i < 7; $i++) {
            CarbonImmutable::setTestNow($start->addSeconds(30 * $i));
            $this->post('/account/api-keys', ['name' => 'laptop', 'code' => $this->totpCode($secret)])->assertRedirect('/account/api-keys');
            $this->assertNull($this->errorFor('code'), 'step-up '.$i);
        }
        $good = $this->totpCode($secret, 1);
        $wrong = $good === '000000' ? '111111' : '000000';
        for ($i = 0; $i < 5; $i++) {
            $this->post('/account/api-keys', ['name' => 'laptop', 'code' => $wrong]);
        }
        CarbonImmutable::setTestNow($start->addSeconds(30 * 7));
        $this->post('/account/api-keys', ['name' => 'laptop', 'code' => $good])->assertRedirect('/account/api-keys');
        $this->assertStringContainsString('too many codes', (string) $this->errorFor('code'));
        CarbonImmutable::setTestNow();
    }

    public function test_api_keys_of_accounts_without_two_factor_ask_for_no_code(): void
    {
        Http::fake([self::CORE.'/account/api-keys' => Http::response(['items' => []])]);
        $this->signIn($this->makeUser());
        $this->get('/account/api-keys')->assertOk()->assertDontSee('id="api-key-code"', false);
    }

    public function test_look_alike_spellings_of_reserved_names_are_refused(): void
    {
        foreach (['adm1n', 'admln', 'adrnin', 'a_d_m_i_n', 'r00t', 'm0d', 'supp0rt', '5ecurity', 'm0derat0r', 'd0x1and', 'vvvvvv', 'staff_', 'adm_1n'] as $name) {
            $this->assertSame('username_reserved', UsernamePolicy::violation($name), $name);
        }
        foreach (['admins', 'alice_01', 'modest', 'rooted', 'landing', 'bob_02'] as $name) {
            $this->assertNull(UsernamePolicy::violation($name), $name);
        }
        $this->post('/register', ['username' => 'Adm1n', 'password_proof' => self::proof(), 'vault_wrap' => self::vaultWrap(), 'no_reset' => '1'])->assertRedirect('/register');
        $this->assertSame($this->t('account.errors.username_reserved'), $this->errorFor('username'));
        $this->assertSame(0, DB::table('users')->count());
    }

    public function test_a_password_change_discards_a_pending_second_factor_step(): void
    {
        $user = $this->makeUser();
        $secret = $this->enableTotp($user);
        $this->post('/login', ['username' => 'alice_01', 'password_proof' => self::proof()])->assertRedirect('/login/2fa');
        $this->travel(10)->seconds();
        $user->forceFill(['password_changed_at' => now()])->save();
        $this->post('/login/2fa', ['code' => $this->totpCode($secret)])->assertRedirect('/login');
        $this->assertGuest();
        $this->assertNull(session(Authenticator::PENDING));
    }

    public function test_a_pending_step_started_after_the_password_change_still_works(): void
    {
        $user = $this->makeUser();
        $secret = $this->enableTotp($user);
        $this->travel(10)->seconds();
        $this->post('/login', ['username' => 'alice_01', 'password_proof' => self::proof()])->assertRedirect('/login/2fa');
        $this->post('/login/2fa', ['code' => $this->totpCode($secret)])->assertRedirect('/account');
        $this->assertAuthenticatedAs($user);
    }

    public function test_weak_argon2id_parameters_refuse_to_boot_outside_the_test_environment(): void
    {
        foreach ([['memory' => 32768, 'time' => 3], ['memory' => 65536, 'time' => 2]] as $weak) {
            config(['hashing.argon.memory' => $weak['memory'], 'hashing.argon.time' => $weak['time']]);
            try {
                AppServiceProvider::checkHashing(false);
                $this->fail('weak parameters accepted');
            } catch (MisconfiguredService $exception) {
                $this->assertSame('hashing', $exception->variable);
            }
            AppServiceProvider::checkHashing(true);
        }
    }

    public function test_a_driver_other_than_argon2id_refuses_to_boot_everywhere(): void
    {
        config(['hashing.driver' => 'bcrypt', 'hashing.argon.memory' => 65536, 'hashing.argon.time' => 3]);
        $this->expectException(MisconfiguredService::class);
        AppServiceProvider::checkHashing(true);
    }

    public function test_the_production_argon2id_parameters_are_accepted_outside_the_test_environment(): void
    {
        $this->app['env'] = 'production';
        config(['hashing.argon.memory' => PasswordHasher::MIN_MEMORY, 'hashing.argon.time' => PasswordHasher::MIN_TIME]);
        Route::pattern('id', 'x');
        (new AppServiceProvider($this->app))->boot();
        $this->assertSame('[0-9A-Za-z]{12}', Route::getPatterns()['id'] ?? null);
    }

    private function raceOn(string $bucket, int $concurrent): void
    {
        $this->app->instance(RateLimiter::class, new RateLimiter(new Repository(new RacingArrayStore($bucket, $concurrent))));
    }

    /** @return list<string> */
    private function flashedCodes(): array
    {
        $codes = session(TwoFactorController::CODES_FLASH);

        return is_array($codes) ? array_values(array_filter($codes, is_string(...))) : [];
    }

    /** @return list<string> */
    private function outcomes(): array
    {
        return $this->dbColumn('SELECT outcome FROM login_attempts ORDER BY id');
    }
}

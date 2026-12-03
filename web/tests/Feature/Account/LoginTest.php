<?php

declare(strict_types=1);

namespace Tests\Feature\Account;

use App\Auth\AccountKeys;
use App\Auth\Authenticator;
use App\Auth\ClientIp;
use App\Auth\SessionRegistry;
use App\Http\Controllers\Account\LoginController;
use App\Models\User;
use App\Seal\Tags;
use Carbon\CarbonImmutable;
use Illuminate\Foundation\Testing\RefreshDatabase;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Hash;
use Illuminate\Support\Facades\Http;
use Illuminate\Testing\TestResponse;
use Symfony\Component\HttpFoundation\Response;
use Tests\Feature\Account\Concerns\UsesAccounts;
use Tests\TestCase;

final class LoginTest extends TestCase
{
    use RefreshDatabase;
    use UsesAccounts;

    protected function setUp(): void
    {
        parent::setUp();
        Http::fake([self::CORE.'/stats' => Http::response(['active_pastes' => 1, 'pastes_last_24h' => 1])]);
    }

    public function test_login_page_renders_without_a_named_password_field_and_starts_the_crypto_worker(): void
    {
        $response = $this->get('/login')->assertOk()->assertSee('name="username"', false)->assertDontSee('name="password"', false);
        $policy = (string) $response->headers->get('Content-Security-Policy');
        $this->assertStringContainsString("'wasm-unsafe-eval'", $policy);
        $this->assertStringContainsString("worker-src 'self' blob:", $policy);
    }

    public function test_successful_login_regenerates_the_session_and_registers_it(): void
    {
        $user = $this->makeUser();
        $this->get('/login');
        $before = $this->currentSessionId();

        $this->post('/login', ['username' => 'Alice_01', 'password_proof' => self::proof()])
            ->assertStatus(303)
            ->assertRedirect('/account');

        $this->assertAuthenticatedAs($user);
        $this->assertNotSame($before, $this->currentSessionId());
        $key = session(SessionRegistry::KEY);
        $this->assertIsString($key);
        $this->assertSame($user->id, $this->dbValue("SELECT user_id::text FROM user_sessions WHERE key_hash = decode(?, 'hex') AND revoked_at IS NULL", [hash('sha256', (string) hex2bin($key))]));
        $this->assertNotNull($user->refresh()->last_login_at);
        $this->assertSame(['success'], $this->outcomes());
    }

    public function test_unknown_user_and_wrong_password_answer_identically(): void
    {
        $this->makeUser();
        $wrong = $this->post('/login', ['username' => 'alice_01', 'password_proof' => self::proof('not-the-password')]);
        $wrongError = $this->errorFor('login');
        $this->flushSession();
        $unknown = $this->post('/login', ['username' => 'nobody_here', 'password_proof' => self::proof('not-the-password')]);
        $unknownError = $this->errorFor('login');

        $wrong->assertStatus(303)->assertRedirect('/login');
        $unknown->assertStatus(303)->assertRedirect('/login');
        $this->assertSame($this->t('account.login.invalid'), $wrongError);
        $this->assertSame($wrongError, $unknownError);
        $this->assertGuest();
        $this->assertSame(['bad_credentials', 'bad_credentials'], $this->outcomes());
    }

    public function test_a_failed_login_keeps_the_username_and_never_the_proof(): void
    {
        $this->makeUser();
        $this->post('/login', ['username' => 'alice_01', 'password_proof' => self::proof('not-the-password')])->assertRedirect('/login');
        $this->assertSame('alice_01', session()->getOldInput('username'));
        $this->assertNull(session()->getOldInput('password_proof'));
        $this->post('/login', ['username' => "evil\u{202E}name", 'password_proof' => self::proof('not-the-password')])->assertRedirect('/login');
        $this->assertNull(session()->getOldInput('username'));
    }

    public function test_malformed_or_missing_proofs_never_match(): void
    {
        $this->makeUser();
        $canonical = self::proof();
        $padded = $canonical.'=';
        $last = mb_strpos('ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_', $canonical[42]);
        $nonCanonical = mb_substr($canonical, 0, 42).'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_'[(int) $last | 1];
        foreach ([null, '', $padded, mb_substr($canonical, 0, 42), $canonical.'A', '+'.mb_substr($canonical, 1), $nonCanonical, ['x']] as $proof) {
            $body = ['username' => 'alice_01'];
            if ($proof !== null) {
                $body['password_proof'] = $proof;
            }
            $this->post('/login', $body)->assertRedirect('/login');
            $this->assertGuest();
        }
        $this->post('/login', ['username' => 'alice_01', 'password_proof' => $canonical])->assertRedirect('/account');
    }

    public function test_the_stored_verifier_is_keyed_and_bound_to_the_account(): void
    {
        $alice = $this->makeUser();
        $bob = $this->makeUser('bob_02');
        $verifier = $this->dbValue("SELECT encode(auth_verifier, 'hex') FROM users WHERE id = ?", [$alice->id]);
        $this->assertIsString($verifier);
        $this->assertNotSame(bin2hex(self::authKey(self::PASSWORD)), $verifier);
        $this->assertNotSame($verifier, $this->dbValue("SELECT encode(auth_verifier, 'hex') FROM users WHERE id = ?", [$bob->id]));
        $this->assertSame('', $this->dbValue('SELECT password FROM users WHERE id = ?', [$alice->id]));
        DB::update('UPDATE users SET auth_verifier = (SELECT auth_verifier FROM users WHERE id = ?) WHERE id = ?', [$alice->id, $bob->id]);
        $this->post('/login', ['username' => 'bob_02', 'password_proof' => self::proof()])->assertRedirect('/login');
        $this->assertGuest();
    }

    public function test_a_legacy_account_is_asked_once_more_without_a_failure_being_counted(): void
    {
        $user = $this->makeLegacyUser();
        $this->post('/login', ['username' => 'alice_01', 'password_proof' => self::proof()])->assertStatus(303)->assertRedirect('/login');
        $this->assertGuest();
        $this->assertTrue(session(LoginController::LEGACY_FLASH));
        $this->assertSame('alice_01', session()->getOldInput('username'));
        $this->assertNull($this->errorFor('login'));
        $this->assertSame([], $this->outcomes());
        $this->get('/login')->assertOk()
            ->assertSee('<input type="hidden" name="legacy_upgrade" value="1">', false)
            ->assertSee('<input type="hidden" name="user_id" value="'.$user->id.'">', false);
        $this->get('/login')->assertDontSee('name="user_id"', false);
        $this->forgetSessionCookie();
        $this->get('/login')->assertDontSee('name="user_id"', false);
        $this->postJson('/login', ['username' => 'alice_01', 'password_proof' => self::proof()])
            ->assertStatus(409)->assertExactJson(['status' => 'legacy_password_required', 'user' => $user->id]);
        $this->assertSame(1, $user->refresh()->auth_scheme);
    }

    public function test_the_legacy_upgrade_stores_the_verifier_and_keyring_and_forgets_the_password(): void
    {
        $user = $this->makeLegacyUser();
        $hash = $user->password;
        $this->post('/login', [
            'username' => 'alice_01',
            'legacy_upgrade' => '1',
            'password' => self::PASSWORD,
            'password_proof' => self::proof(),
            'vault_wrap' => self::vaultWrap(),
        ])->assertRedirect('/account');
        $this->assertAuthenticatedAs($user);
        $user->refresh();
        $this->assertSame(2, $user->auth_scheme);
        $this->assertSame('', $this->dbValue('SELECT password FROM users WHERE id = ?', [$user->id]));
        $this->assertSame(1, $user->vault_v);
        $this->assertSame(self::vaultWrap(), app(AccountKeys::class)->wrapOf($user));
        $this->assertNotNull($this->dbValue('SELECT 1 FROM object_keys WHERE domain = 32 AND ref = ?', [$user->id]));
        $this->assertFalse(Hash::check(self::PASSWORD, (string) $this->dbValue('SELECT password FROM users WHERE id = ?', [$user->id])));
        $this->assertNotSame($hash, $user->password);

        $this->post('/logout');
        $this->post('/login', ['username' => 'alice_01', 'password_proof' => self::proof()])->assertRedirect('/account');
        $this->assertAuthenticatedAs($user);
    }

    public function test_the_legacy_upgrade_refuses_wrong_passwords_missing_keys_and_upgraded_accounts(): void
    {
        $legacy = $this->makeLegacyUser();
        $cases = [
            ['password' => 'not-the-password', 'password_proof' => self::proof(), 'vault_wrap' => self::vaultWrap()],
            ['password' => self::PASSWORD, 'vault_wrap' => self::vaultWrap()],
            ['password' => self::PASSWORD, 'password_proof' => self::proof()],
            ['password' => self::PASSWORD, 'password_proof' => self::proof(), 'vault_wrap' => AccountKeys::encode('AKV2'.str_repeat("\x01", 61))],
            ['password_proof' => self::proof(), 'vault_wrap' => self::vaultWrap()],
        ];
        foreach ($cases as $case) {
            $this->post('/login', ['username' => 'alice_01', 'legacy_upgrade' => '1'] + $case)->assertRedirect('/login');
            $this->assertGuest();
            $this->assertSame(1, $legacy->refresh()->auth_scheme);
        }
        $this->makeUser('bob_02');
        $this->post('/login', ['username' => 'bob_02', 'legacy_upgrade' => '1', 'password' => self::PASSWORD, 'password_proof' => self::proof(), 'vault_wrap' => self::vaultWrap()])
            ->assertRedirect('/login');
        $this->assertGuest();
    }

    public function test_json_logins_answer_with_a_status_and_a_location(): void
    {
        $this->makeUser();
        $this->postJson('/login', ['username' => 'alice_01', 'password_proof' => self::proof('wrong')])
            ->assertStatus(422)->assertJson(['status' => 'invalid', 'message' => $this->t('account.login.invalid')]);
        $this->postJson('/login', ['username' => 'alice_01', 'password_proof' => self::proof()])
            ->assertOk()->assertExactJson(['status' => 'ok', 'location' => '/account']);
        $this->assertAuthenticated();
    }

    public function test_login_attempts_store_tags_instead_of_the_typed_name_and_address(): void
    {
        $this->makeUser();
        $this->post('/login', ['username' => 'Alice_01', 'password_proof' => self::proof('wrong')]);
        $this->post('/login', ['username' => 'correct horse battery', 'password_proof' => self::proof('wrong')]);
        $row = DB::selectOne("SELECT username, encode(username_tag, 'hex') AS tag, ip_hash, encode(ip_tag, 'hex') AS ip FROM login_attempts ORDER BY id LIMIT 1");
        $this->assertIsObject($row);
        $this->assertSame(
            ['username' => null, 'tag' => bin2hex(app(Tags::class)->username('alice_01')), 'ip_hash' => null, 'ip' => ClientIp::hashOf('127.0.0.1')],
            get_object_vars($row),
        );
        $this->assertSame(0, (int) $this->dbValue("SELECT count(*) FROM login_attempts WHERE username IS NOT NULL OR convert_from(username_tag, 'LATIN1') LIKE '%horse%'"));
    }

    public function test_a_login_records_the_day_and_sets_a_fresh_keyring_marker(): void
    {
        $this->travelTo(CarbonImmutable::parse('2026-11-04T15:42:17Z'));
        $user = $this->makeUser();
        $this->post('/login', ['username' => 'alice_01', 'password_proof' => self::proof()]);
        $this->assertSame('2026-11-04T00:00:00+00:00', $user->refresh()->last_login_at?->utc()->toIso8601String());
        $marker = session(Authenticator::KEYRING_MARKER);
        $this->assertIsString($marker);
        $this->assertMatchesRegularExpression('/\A[A-Za-z0-9_-]{43}\z/', $marker);
        $this->post('/logout');
        $this->post('/login', ['username' => 'alice_01', 'password_proof' => self::proof()]);
        $this->assertNotSame($marker, session(Authenticator::KEYRING_MARKER));
        $this->post('/logout');
        $this->assertNull(session(Authenticator::KEYRING_MARKER));
    }

    public function test_a_sealed_key_service_refuses_logins_without_falling_back(): void
    {
        $this->makeUser();
        $this->keyd()->seal();
        $this->app->forgetScopedInstances();
        $this->post('/login', ['username' => 'alice_01', 'password_proof' => self::proof()])->assertStatus(503);
        $this->assertGuest();
    }

    public function test_ten_consecutive_failures_lock_the_account_even_for_the_right_password(): void
    {
        $this->makeUser();
        for ($i = 0; $i < 10; $i++) {
            $this->post('/login', ['username' => 'alice_01', 'password_proof' => self::proof('wrong-'.$i)]);
        }
        $this->post('/login', ['username' => 'alice_01', 'password_proof' => self::proof()])->assertRedirect('/login');
        $this->assertGuest();
        $this->assertSame($this->t('account.login.throttled', ['minutes' => 15]), $this->errorFor('login'));
        $this->assertSame('throttled', $this->outcomes()[10]);

        $this->travel(16)->minutes();
        $this->post('/login', ['username' => 'alice_01', 'password_proof' => self::proof()])->assertRedirect('/account');
        $this->assertAuthenticated();
    }

    public function test_unknown_usernames_lock_the_same_way(): void
    {
        for ($i = 0; $i < 11; $i++) {
            $this->post('/login', ['username' => 'ghost_user', 'password_proof' => self::proof('wrong-'.$i)]);
        }
        $this->assertSame($this->t('account.login.throttled', ['minutes' => 15]), $this->errorFor('login'));
    }

    public function test_a_successful_login_resets_the_failure_count(): void
    {
        $user = $this->makeUser();
        for ($i = 0; $i < 9; $i++) {
            $this->post('/login', ['username' => 'alice_01', 'password_proof' => self::proof('wrong-'.$i)]);
        }
        $this->post('/login', ['username' => 'alice_01', 'password_proof' => self::proof()])->assertRedirect('/account');
        $this->post('/logout');
        for ($i = 0; $i < 9; $i++) {
            $this->post('/login', ['username' => 'alice_01', 'password_proof' => self::proof('wrong-'.$i)]);
        }
        $this->post('/login', ['username' => 'alice_01', 'password_proof' => self::proof()])->assertRedirect('/account');
        $this->assertAuthenticatedAs($user);
    }

    public function test_one_address_is_limited_to_twenty_attempts(): void
    {
        $this->makeUser('target_user');
        for ($i = 0; $i < 20; $i++) {
            $this->post('/login', ['username' => 'spray_'.$i, 'password_proof' => self::proof('wrong-password')]);
        }
        $this->post('/login', ['username' => 'target_user', 'password_proof' => self::proof()])->assertRedirect('/login');
        $this->assertGuest();
        $this->assertSame($this->t('account.login.throttled', ['minutes' => 15]), $this->errorFor('login'));
    }

    public function test_banned_users_cannot_sign_in(): void
    {
        $admin = $this->makeUser('root_admin', 'admin');
        $user = $this->makeUser();
        User::query()->whereKey($user->id)->update(['banned_at' => CarbonImmutable::now(), 'banned_by' => $admin->id, 'ban_reason' => 'spam']);

        $this->post('/login', ['username' => 'alice_01', 'password_proof' => self::proof()])->assertRedirect('/login');
        $this->assertGuest();
        $this->assertSame($this->t('account.login.banned'), $this->errorFor('login'));
    }

    public function test_malformed_input_is_rejected_without_a_lookup(): void
    {
        $this->post('/login', ['username' => ['x'], 'password_proof' => self::proof()])->assertRedirect('/login');
        $this->post('/login', ['username' => str_repeat('a', 65), 'password_proof' => self::proof()])->assertRedirect('/login');
        $this->post('/login', ['password_proof' => self::proof()])->assertRedirect('/login');
        $this->assertGuest();
        $this->assertSame([], $this->outcomes());
    }

    public function test_logout_revokes_the_registry_row_and_invalidates_the_session(): void
    {
        $user = $this->makeUser();
        $id = $this->signIn($user);
        $this->post('/logout')->assertStatus(303)->assertRedirect('/');
        $this->assertGuest();
        $this->assertSame('revoked', $this->sessionState($id));
    }

    public function test_signed_in_users_are_sent_away_from_login(): void
    {
        $this->signIn($this->makeUser());
        $this->get('/login')->assertRedirect();
        $this->get('/register')->assertRedirect();
    }

    public function test_intended_paths_must_be_local(): void
    {
        $this->makeUser();
        $this->withSession(['url.intended' => 'https://evil.example/steal'])
            ->post('/login', ['username' => 'alice_01', 'password_proof' => self::proof()])
            ->assertRedirect('/account');
        $this->post('/logout');
        $this->withSession(['url.intended' => url('/account/api-keys')])
            ->post('/login', ['username' => 'alice_01', 'password_proof' => self::proof()])
            ->assertRedirect('/account/api-keys');
    }

    public function test_login_marks_the_password_as_recently_confirmed(): void
    {
        $this->makeUser();
        $this->post('/login', ['username' => 'alice_01', 'password_proof' => self::proof()]);
        $this->assertIsInt(session(Authenticator::REAUTH_AT));
        $this->assertNull(session(Authenticator::SECOND_FACTOR_AT));
    }

    public function test_a_browser_without_a_session_tries_again_and_finishes_the_legacy_step_with_the_shown_form(): void
    {
        $this->app->detectEnvironment(static fn (): string => 'qa');
        $user = $this->makeLegacyUser();
        $same = ['Sec-Fetch-Site' => 'same-origin'];
        $cookie = config()->string('session.cookie');

        $this->withHeaders($same)->post('/login', ['_token' => self::loginToken($this->get('/login')), 'username' => 'nobody_here', 'password_proof' => self::proof()])
            ->assertStatus(303)->assertRedirect('/login')->assertCookie($cookie);
        $retry = $this->get('/login')->assertOk()->assertCookieNotExpired($cookie);
        $this->withHeaders($same)->post('/login', ['_token' => self::loginToken($retry), 'username' => 'alice_01', 'password_proof' => self::proof()])
            ->assertStatus(303)->assertRedirect('/login');
        $legacy = $this->get('/login')->assertOk()->assertSee('<input type="hidden" name="legacy_upgrade" value="1">', false)->assertCookieNotExpired($cookie);
        $this->withHeaders($same)->post('/login', [
            '_token' => self::loginToken($legacy),
            'username' => 'alice_01',
            'legacy_upgrade' => '1',
            'password' => self::PASSWORD,
            'password_proof' => self::proof(),
            'vault_wrap' => self::vaultWrap(),
        ])->assertStatus(303)->assertRedirect('/account');
        $this->assertAuthenticatedAs($user);
        $this->assertSame(2, $user->refresh()->auth_scheme);
    }

    /** @return list<string> */
    private function outcomes(): array
    {
        return $this->dbColumn('SELECT outcome FROM login_attempts ORDER BY id');
    }

    /** @param TestResponse<Response> $page */
    private static function loginToken(TestResponse $page): string
    {
        $found = preg_match('#<form[^>]*action="http://127\.0\.0\.1/login"[^>]*>.*?name="_token" value="([A-Za-z0-9_-]+)"#s', (string) $page->getContent(), $form);

        return $found === 1 ? $form[1] : '';
    }
}

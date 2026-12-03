<?php

declare(strict_types=1);

namespace Tests\Feature\Security;

use App\Auth\SessionRegistry;
use App\Auth\WebAuthn\PasskeyStore;
use App\Console\Commands\SealMigrate;
use App\Http\Controllers\Account\KeyringController;
use App\Seal\EpochSeals;
use App\Seal\Purpose;
use App\Seal\Seals;
use App\Seal\Tags;
use App\Support\Http\Secrets;
use Illuminate\Foundation\Testing\RefreshDatabase;
use Illuminate\Session\Store;
use Illuminate\Support\Facades\Crypt;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\Facades\RateLimiter;
use Tests\Feature\Account\Concerns\UsesAccounts;
use Tests\TestCase;

final class SealingTest extends TestCase
{
    use RefreshDatabase;
    use UsesAccounts;

    public function test_the_session_is_stored_sealed_and_bound_to_its_id(): void
    {
        $this->coreService('POST /pow/challenge', Http::response(['challenge' => 'v1.register.18.1793427200.AQIDBAUGBwgJCgsMDQ4PEA.AeTd0123456789abcdefghijklmnopqrstuvwxyzABC', 'bits' => 18, 'expires_at' => '2026-10-31T09:10:00Z']));
        $this->get('/register')->assertOk();
        $store = app('session.store');
        $this->assertInstanceOf(Store::class, $store);
        $id = $store->getId();
        $raw = $store->getHandler()->read($id);
        $this->assertIsString($raw);
        $this->assertMatchesRegularExpression('/\A[0-9]{1,10}\.[A-Za-z0-9_-]+\z/', $raw);
        $this->assertStringNotContainsString('_token', $raw);
        $token = $store->token();
        $this->assertIsString($token);
        $this->assertStringNotContainsString($token, $raw);

        $seals = app(EpochSeals::class);
        $opened = $seals->open(Purpose::Session, $id, $raw);
        $this->assertIsString($opened);
        $this->assertStringContainsString($token, $opened);
        $this->assertNull($seals->open(Purpose::Session, str_repeat('a', 40), $raw));
        $this->assertNull($seals->open(Purpose::Cache, $id, $raw));
        $this->assertNull($seals->open(Purpose::Session, $id, $raw.'A'));
        $this->assertNull($seals->open(Purpose::Session, $id, '1.'.mb_substr($raw, (int) mb_strpos($raw, '.') + 1)));
    }

    public function test_a_session_holding_a_whole_fork_draft_still_seals(): void
    {
        $seals = app(EpochSeals::class);
        $data = (string) json_encode(['fork_draft' => ['content' => str_repeat("\n\u{00e9}", 1_048_576)]]);
        $this->assertGreaterThan(6_000_000, mb_strlen($data, '8bit'));
        $sealed = $seals->seal(Purpose::Session, str_repeat('b', 40), $data);
        $this->assertSame($data, $seals->open(Purpose::Session, str_repeat('b', 40), $sealed));
    }

    public function test_a_sealed_key_service_turns_pages_into_a_short_503(): void
    {
        $this->keyd()->seal();
        $this->get('/login')->assertStatus(503)->assertHeader('Retry-After', '30');
        $this->keyd()->unseal();
        $this->get('/login')->assertOk();
    }

    public function test_the_keyring_island_names_only_the_account_and_the_wrap_comes_from_its_own_route(): void
    {
        $user = $this->makeUser();
        $this->signIn($user);
        $this->assertStringNotContainsString('id="doxland-keyring"', (string) $this->get('/inbox')->assertOk()->getContent());

        $marker = str_repeat('A', 43);
        $this->withSession(['doxland.keyring_marker' => $marker]);
        $html = (string) $this->get('/inbox')->assertOk()->getContent();
        $this->assertSame(1, preg_match('#<script type="application/json" id="doxland-keyring"(?: nonce="[^"]+")?>(.*?)</script>#s', $html, $match));
        $this->assertSame(['user' => $user->id], json_decode($match[1] ?? '', true, 4, JSON_THROW_ON_ERROR));
        $this->assertStringNotContainsString($marker, $match[1] ?? '');
        $this->assertStringNotContainsString(self::vaultWrap(), $html);

        $this->get('/account/keyring/wrap', ['Accept' => 'application/json'])->assertForbidden()->assertJsonPath('error.code', 'forbidden');
        $this->get('/account/keyring/wrap', ['Sec-Fetch-Site' => 'cross-site'])->assertForbidden();
        $this->get('/account/keyring/wrap', ['Sec-Fetch-Site' => 'same-origin', 'X-Doxland-Nav' => '1', 'Sec-Fetch-Dest' => 'empty'])->assertForbidden();
        $wrap = $this->get('/account/keyring/wrap', ['Sec-Fetch-Site' => 'same-origin'])->assertOk()
            ->assertExactJson(['wrap' => self::vaultWrap()])
            ->assertHeader('Cache-Control', 'no-store, private')
            ->assertHeader(Secrets::HEADER, 'no');
        $this->assertFalse($wrap->headers->has('ETag'));

        $legacy = $this->makeLegacyUser('bob_02');
        $this->signIn($legacy);
        $this->withSession(['doxland.keyring_marker' => $marker]);
        $html = (string) $this->get('/inbox')->assertOk()->getContent();
        $this->assertSame(1, preg_match('#<script type="application/json" id="doxland-keyring"(?: nonce="[^"]+")?>(.*?)</script>#s', $html, $match));
        $this->assertSame(['user' => $legacy->id], json_decode($match[1] ?? '', true, 4, JSON_THROW_ON_ERROR));
        $this->get('/account/keyring/wrap', ['Sec-Fetch-Site' => 'same-origin'])->assertOk()->assertExactJson(['wrap' => null]);
        for ($i = 1; $i < KeyringController::PER_MINUTE; $i++) {
            $this->get('/account/keyring/wrap', ['Sec-Fetch-Site' => 'same-origin'])->assertOk();
        }
        $this->get('/account/keyring/wrap', ['Sec-Fetch-Site' => 'same-origin'])->assertStatus(429)->assertHeader('Retry-After');
        $this->assertSame(0, RateLimiter::attempts('keyring-wrap:'.$legacy->id));
        $this->assertGreaterThan(KeyringController::PER_MINUTE, RateLimiter::attempts('keyring-wrap:'.app(Tags::class)->throttleKey('keyring_wrap', $legacy->id)));
    }

    public function test_the_keyring_wrap_needs_an_account(): void
    {
        $this->get('/account/keyring/wrap', ['Sec-Fetch-Site' => 'same-origin'])->assertRedirect();
    }

    public function test_the_migration_seals_every_plaintext_column_once(): void
    {
        $user = $this->makeUser();
        $staff = $this->staff('admin', 'root_admin');
        DB::update('UPDATE users SET ban_reason = ?, banned_at = now(), banned_by = ? WHERE id = ?', ['old reason 7Q', $staff->id, $user->id]);
        DB::insert(
            "INSERT INTO user_passkeys (user_id, credential_id, public_key, algorithm, backup_eligible, backup_state, discoverable, name) VALUES (?, decode(?, 'hex'), decode(?, 'hex'), -7, false, false, true, 'my old key')",
            [$user->id, str_repeat('01', 16), str_repeat('02', 77)],
        );
        $session = $this->registerSession($user);
        DB::update("UPDATE user_sessions SET user_agent = 'Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0', summary_sealed = NULL WHERE id = ?", [$session['id']]);
        DB::insert("INSERT INTO login_attempts (username, user_id, ip_hash, outcome) VALUES ('alice_01', ?, decode(?, 'hex'), 'success')", [$user->id, str_repeat('ab', 16)]);
        DB::insert('INSERT INTO user_totp (user_id, secret_encrypted, confirmed_at) VALUES (?, ?, now())', [$user->id, Crypt::encryptString('JBSWY3DPEHPK3PXP')]);

        $this->command('doxland:seal-migrate')->assertSuccessful();
        $this->assertSame(['totp' => 0, 'bans' => 0, 'passkeys' => 0, 'sessions' => 0, 'attempts' => 0], SealMigrate::remaining());

        $seals = app(Seals::class);
        $sealed = $this->dbValue("SELECT encode(ban_reason_sealed, 'hex') FROM users WHERE id = ?", [$user->id]);
        $version = $this->dbValue('SELECT ban_v FROM users WHERE id = ?', [$user->id]);
        $this->assertIsString($sealed);
        $this->assertIsInt($version);
        $this->assertStringNotContainsString(bin2hex('old reason'), $sealed);
        $this->assertSame('old reason 7Q', $seals->open(Purpose::BanReason, $user->id, $user->id, $version, (string) hex2bin($sealed)));

        $passkeys = app(PasskeyStore::class)->forUser($user);
        $this->assertCount(1, $passkeys);
        $this->assertSame('my old key', $passkeys[0]->name);
        $this->assertNull($this->dbValue('SELECT name FROM user_passkeys WHERE user_id = ?', [$user->id]));
        $this->assertSame('Firefox 140 · Linux', app(SessionRegistry::class)->active($user)[0]->device);
        $this->assertSame('', $this->dbValue('SELECT user_agent FROM user_sessions WHERE id = ?', [$session['id']]));
        $this->assertSame(bin2hex(app(Tags::class)->username('alice_01')), $this->dbValue("SELECT encode(username_tag, 'hex') FROM login_attempts WHERE user_id = ?", [$user->id]));
        $this->assertNull($this->dbValue('SELECT ip_hash FROM login_attempts WHERE user_id = ?', [$user->id]));
        $this->assertNull($this->dbValue('SELECT secret_encrypted FROM user_totp WHERE user_id = ?', [$user->id]));
        $this->assertSame(1, $this->dbValue('SELECT secret_v FROM user_totp WHERE user_id = ?', [$user->id]));

        $this->command('doxland:seal-migrate')->assertSuccessful();
        $this->assertSame(1, $this->dbValue('SELECT secret_v FROM user_totp WHERE user_id = ?', [$user->id]));
    }
}

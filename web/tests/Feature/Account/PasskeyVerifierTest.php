<?php

declare(strict_types=1);

namespace Tests\Feature\Account;

use App\Auth\Throttle;
use App\Auth\ThrottleRule;
use App\Auth\WebAuthn\Base64Url;
use App\Auth\WebAuthn\CoseKey;
use App\Auth\WebAuthn\Passkey;
use App\Auth\WebAuthn\PasskeyChallenges;
use App\Auth\WebAuthn\PasskeyFailure;
use App\Auth\WebAuthn\Passkeys;
use App\Auth\WebAuthn\PasskeyStore;
use App\Auth\WebAuthn\Verifier;
use App\Models\User;
use Carbon\CarbonImmutable;
use Closure;
use Illuminate\Foundation\Testing\RefreshDatabase;
use Illuminate\Session\ArraySessionHandler;
use Illuminate\Session\Store;
use Illuminate\Support\Facades\DB;
use PHPUnit\Framework\Attributes\DataProvider;
use Tests\Feature\Account\Concerns\UsesAccounts;
use Tests\Support\Bytes;
use Tests\Support\Cbor;
use Tests\Support\SyntheticAuthenticator;
use Tests\TestCase;

final class PasskeyVerifierTest extends TestCase
{
    use RefreshDatabase;
    use UsesAccounts;

    private Store $session;

    protected function setUp(): void
    {
        parent::setUp();
        config(['app.url' => 'http://localhost:21080']);
        $this->session = new Store('test', new ArraySessionHandler(10));
    }

    /** @return iterable<string, array{0: int}> */
    public static function algorithms(): iterable
    {
        yield 'EdDSA' => [CoseKey::EDDSA];
        yield 'ES256' => [CoseKey::ES256];
        yield 'RS256' => [CoseKey::RS256];
    }

    #[DataProvider('algorithms')]
    public function test_registers_and_asserts_with_every_algorithm(int $algorithm): void
    {
        $user = $this->makeUser();
        $authenticator = new SyntheticAuthenticator($algorithm);
        $passkey = $this->register($user, $authenticator, true);
        $this->assertSame($algorithm, $passkey->algorithm);
        $this->assertSame(['internal', 'hybrid'], $passkey->transports);
        $this->assertTrue($passkey->discoverable);
        $this->assertTrue($passkey->passwordless);

        $handle = app(PasskeyStore::class)->handle($user);
        $assertion = app(Verifier::class)->assert($this->session, 'login', $authenticator->assertion($this->challenge('login'), $handle), null);
        $this->assertSame($user->id, $assertion->user->id);
        $this->assertSame(1, (int) $this->dbValue('SELECT sign_count FROM user_passkeys WHERE id = ?', [$passkey->id]));
        $this->assertNotNull($this->dbValue('SELECT last_used_at::text FROM user_passkeys WHERE id = ?', [$passkey->id]));

        $other = app(Verifier::class)->assert($this->session, 'reauth', $authenticator->assertion($this->challenge('reauth'), null), $user);
        $this->assertSame($passkey->id, $other->passkey->id);
    }

    public function test_the_user_handle_is_random_stable_and_unique(): void
    {
        $alice = $this->makeUser();
        $bob = $this->makeUser('bob_02');
        $store = app(PasskeyStore::class);
        $handle = $store->handle($alice);
        $this->assertSame(32, mb_strlen($handle, '8bit'));
        $this->assertSame($handle, $store->handle($alice));
        $this->assertNotSame($handle, $store->handle($bob));
        $this->assertStringNotContainsString(str_replace('-', '', $alice->id), bin2hex($handle));
        $this->assertSame($alice->id, $store->userByHandle($handle)?->id);
        $this->assertNull($store->userByHandle(str_repeat("\0", 32)));
    }

    public function test_challenges_are_single_use_bound_to_their_purpose_and_expire(): void
    {
        $user = $this->makeUser();
        $authenticator = new SyntheticAuthenticator;
        $challenge = $this->challenge('register');
        $response = $authenticator->registration($challenge);
        app(Verifier::class)->register($this->session, $user, $response, false);
        $this->assertFailure('challenge', fn (): mixed => app(Verifier::class)->register($this->session, $user, $response, false));

        $this->assertFailure('challenge', fn (): mixed => app(Verifier::class)->register($this->session, $user, (new SyntheticAuthenticator)->registration($this->challenge('login')), false));
        $this->assertFailure('challenge', fn (): mixed => app(Verifier::class)->register($this->session, $user, (new SyntheticAuthenticator)->registration(Base64Url::encode(random_bytes(32))), false));

        $late = $this->challenge('register');
        $this->travelTo(CarbonImmutable::now()->addSeconds(PasskeyChallenges::TTL + 1));
        $this->assertFailure('challenge', fn (): mixed => app(Verifier::class)->register($this->session, $user, (new SyntheticAuthenticator)->registration($late), false));
    }

    public function test_a_challenge_spent_in_one_session_cannot_be_replayed_from_a_copy(): void
    {
        $user = $this->makeUser();
        $challenge = $this->challenge('register');
        $copy = new Store('copy', new ArraySessionHandler(10));
        $copy->put('doxland.webauthn.register', $this->session->get('doxland.webauthn.register'));
        app(Verifier::class)->register($this->session, $user, (new SyntheticAuthenticator)->registration($challenge), false);
        $this->assertFailure('challenge', fn (): mixed => app(Verifier::class)->register($copy, $user, (new SyntheticAuthenticator)->registration($challenge), false));
    }

    /** @return iterable<string, array{0: string, 1: Closure(SyntheticAuthenticator, string): string}> */
    public static function badRegistrations(): iterable
    {
        yield 'assertion type' => ['client_type', static fn (SyntheticAuthenticator $a, string $c): string => $a->registration($c, ['type' => 'webauthn.get'])];
        yield 'other origin' => ['origin', static fn (SyntheticAuthenticator $a, string $c): string => $a->registration($c, ['origin' => 'https://evil.example'])];
        yield 'origin with a trailing slash' => ['origin', static fn (SyntheticAuthenticator $a, string $c): string => $a->registration($c, ['origin' => 'http://localhost:21080/'])];
        yield 'cross origin' => ['cross_origin', static fn (SyntheticAuthenticator $a, string $c): string => $a->registration($c, ['crossOrigin' => true])];
        yield 'top origin' => ['top_origin', static fn (SyntheticAuthenticator $a, string $c): string => $a->registration($c, ['topOrigin' => 'http://localhost:21080'])];
        yield 'rp id hash' => ['rp_id_hash', static fn (SyntheticAuthenticator $a, string $c): string => $a->registration($c, [], $a->authData(true, null, '', 'evil.example'))];
        yield 'user not present' => ['user_present', static fn (SyntheticAuthenticator $a, string $c): string => $a->registration($c, [], $a->authData(true, 0x04 | 0x40))];
        yield 'user not verified' => ['user_verified', static fn (SyntheticAuthenticator $a, string $c): string => $a->registration($c, [], $a->authData(true, 0x01 | 0x40))];
        yield 'backup state without eligibility' => ['backup_state', static fn (SyntheticAuthenticator $a, string $c): string => $a->registration($c, [], $a->authData(true, 0x01 | 0x04 | 0x10 | 0x40))];
        yield 'no attested data' => ['attested_flag', static fn (SyntheticAuthenticator $a, string $c): string => $a->registration($c, [], $a->authData(false))];
        yield 'trailing bytes' => ['authdata_trailing', static fn (SyntheticAuthenticator $a, string $c): string => $a->registration($c, [], $a->authData(true, null, "\x00"))];
        yield 'unknown member' => ['unknown_member', static fn (SyntheticAuthenticator $a, string $c): string => $a->registration($c, [], null, ['authenticatorAttachment' => 'platform'])];
        yield 'id differs from rawId' => ['credential_shape', static fn (SyntheticAuthenticator $a, string $c): string => $a->registration($c, [], null, ['id' => Base64Url::encode(random_bytes(32))])];
        yield 'credential id mismatch' => ['credential_id', static fn (SyntheticAuthenticator $a, string $c): string => $a->registration($c, [], $a->authData(true, null, '', null, $a->attestedData(null, random_bytes(32))))];
        yield 'duplicate cose key' => ['cbor_duplicate', static fn (SyntheticAuthenticator $a, string $c): string => $a->registration($c, [], $a->authData(true, null, '', null, $a->attestedData([...$a->coseEntries(), [1, 2]])))];
        yield 'extra cose member' => ['cose_algorithm', static fn (SyntheticAuthenticator $a, string $c): string => $a->registration($c, [], $a->authData(true, null, '', null, $a->attestedData([...$a->coseEntries(), [-4, new Bytes('x')]])))];
        yield 'unknown algorithm' => ['cose_algorithm', static fn (SyntheticAuthenticator $a, string $c): string => $a->registration($c, [], $a->authData(true, null, '', null, $a->attestedData([[1, 2], [3, -35], [-1, 2], [-2, new Bytes(str_repeat('a', 48))], [-3, new Bytes(str_repeat('b', 48))]])))];
        yield 'point not on the curve' => ['cose_key', static fn (SyntheticAuthenticator $a, string $c): string => $a->registration($c, [], $a->authData(true, null, '', null, $a->attestedData([[1, 2], [3, -7], [-1, 1], [-2, new Bytes(str_repeat("\x01", 32))], [-3, new Bytes(str_repeat("\x02", 32))]])))];
        yield 'small order ed25519 key' => ['cose_key', static fn (SyntheticAuthenticator $a, string $c): string => $a->registration($c, [], $a->authData(true, null, '', null, $a->attestedData([[1, 1], [3, -8], [-1, 6], [-2, new Bytes(str_repeat("\0", 31)."\x80")]])))];
        yield 'short rsa key' => ['cose_key', static fn (SyntheticAuthenticator $a, string $c): string => $a->registration($c, [], $a->authData(true, null, '', null, $a->attestedData([[1, 3], [3, -257], [-1, new Bytes("\xC1".str_repeat("\x11", 127))], [-2, new Bytes("\x01\x00\x01")]])))];
        yield 'rsa exponent three' => ['cose_key', static fn (SyntheticAuthenticator $a, string $c): string => $a->registration($c, [], $a->authData(true, null, '', null, $a->attestedData([[1, 3], [3, -257], [-1, new Bytes("\xC1".str_repeat("\x11", 255))], [-2, new Bytes("\x03")]])))];
        yield 'cose text key confusion' => ['cose_algorithm', static fn (SyntheticAuthenticator $a, string $c): string => $a->registration($c, [], $a->authData(true, null, '', null, $a->attestedData([['1', 2], [3, -7], [-1, 1], [-2, new Bytes(str_repeat('a', 32))], [-3, new Bytes(str_repeat('b', 32))]])))];
        yield 'indefinite length' => ['cbor_length', static fn (SyntheticAuthenticator $a, string $c): string => $a->registration($c, [], null, [], null, "\xBF".Cbor::encode('fmt').Cbor::encode('none')."\xFF")];
        yield 'tagged value' => ['cbor_tag', static fn (SyntheticAuthenticator $a, string $c): string => $a->registration($c, [], null, [], null, Cbor::map([['fmt', 'none'], ['attStmt', Cbor::raw("\xC1".Cbor::encode(1))], ['authData', new Bytes($a->authData(true))]]))];
        yield 'float value' => ['cbor_simple', static fn (SyntheticAuthenticator $a, string $c): string => $a->registration($c, [], null, [], null, Cbor::map([['fmt', 'none'], ['attStmt', Cbor::raw("\xFA\x3F\x80\x00\x00")], ['authData', new Bytes($a->authData(true))]]))];
        yield 'too deep' => ['cbor_depth', static fn (SyntheticAuthenticator $a, string $c): string => $a->registration($c, [], null, [], null, Cbor::map([['fmt', 'none'], ['attStmt', Cbor::raw(str_repeat("\x81", 9).Cbor::encode(0))], ['authData', new Bytes($a->authData(true))]]))];
        yield 'attestation statement not a map' => ['attestation', static fn (SyntheticAuthenticator $a, string $c): string => $a->registration($c, [], null, [], null, Cbor::map([['fmt', 'none'], ['attStmt', 'none'], ['authData', new Bytes($a->authData(true))]]))];
        yield 'extra attestation member' => ['attestation', static fn (SyntheticAuthenticator $a, string $c): string => $a->registration($c, [], null, [], null, Cbor::map([['fmt', 'none'], ['attStmt', Cbor::raw(Cbor::map([]))], ['authData', new Bytes($a->authData(true))], ['ep', true]]))];
        yield 'duplicate json member' => ['json_duplicate', static fn (SyntheticAuthenticator $a, string $c): string => mb_substr($a->registration($c), 0, -1).',"type":"public-key"}'];
    }

    /** @param Closure(SyntheticAuthenticator, string): string $build */
    #[DataProvider('badRegistrations')]
    public function test_registration_checks_refuse_bad_input(string $reason, Closure $build): void
    {
        $user = $this->makeUser();
        $response = $build(new SyntheticAuthenticator, $this->challenge('register'));
        $this->assertFailure($reason, fn (): mixed => app(Verifier::class)->register($this->session, $user, $response, false));
        $this->assertSame(0, (int) $this->dbValue('SELECT count(*) FROM user_passkeys'));
    }

    public function test_registration_limits_and_discoverability(): void
    {
        $user = $this->makeUser();
        $this->assertFailure('passkey_not_discoverable', fn (): mixed => app(Verifier::class)->register($this->session, $user, (new SyntheticAuthenticator)->registration($this->challenge('register'), [], null, [], false), true));
        $taken = new SyntheticAuthenticator;
        $this->register($user, $taken);
        $this->assertFailure('credential_taken', fn (): mixed => app(Verifier::class)->register($this->session, $this->makeUser('bob_02'), $taken->registration($this->challenge('register')), false));
        for ($i = 1; $i < Passkey::MAX_PER_USER; $i++) {
            $this->register($user, new SyntheticAuthenticator(CoseKey::EDDSA));
        }
        app(Throttle::class)->clear(ThrottleRule::PasskeyRegister, $user->id);
        $this->assertFailure('passkey_limit', fn (): mixed => app(Passkeys::class)->register($this->session, $user, (new SyntheticAuthenticator)->registration($this->challenge('register')), 'one more', false));
        $this->assertSame(Passkey::MAX_PER_USER, app(PasskeyStore::class)->count($user));
    }

    /** @return iterable<string, array{0: string, 1: Closure(SyntheticAuthenticator, string, string): string}> */
    public static function badAssertions(): iterable
    {
        yield 'wrong signature' => ['signature', static fn (SyntheticAuthenticator $a, string $c, string $h): string => $a->assertion($c, null, [], null, [], $a->sign('something else'))];
        yield 'signature over another client data' => ['signature', static fn (SyntheticAuthenticator $a, string $c, string $h): string => $a->assertion($c, null, [], null, ['response' => ['clientDataJSON' => Base64Url::encode($a->clientData('webauthn.get', $c, ['extra' => 'x']))]])];
        yield 'registration type' => ['client_type', static fn (SyntheticAuthenticator $a, string $c, string $h): string => $a->assertion($c, null, ['type' => 'webauthn.create'])];
        yield 'other origin' => ['origin', static fn (SyntheticAuthenticator $a, string $c, string $h): string => $a->assertion($c, null, ['origin' => 'http://localhost:21081'])];
        yield 'rp id hash' => ['rp_id_hash', static fn (SyntheticAuthenticator $a, string $c, string $h): string => $a->assertion($c, null, [], $a->authData(false, null, '', 'localhost.evil'))];
        yield 'attested data on an assertion' => ['attested_flag', static fn (SyntheticAuthenticator $a, string $c, string $h): string => $a->assertion($c, null, [], $a->authData(true))];
        yield 'backup eligibility flip' => ['backup_eligibility', static fn (SyntheticAuthenticator $a, string $c, string $h): string => $a->assertion($c, null, [], $a->authData(false, 0x01 | 0x04 | 0x08))];
        yield 'user not verified' => ['user_verified', static fn (SyntheticAuthenticator $a, string $c, string $h): string => $a->assertion($c, null, [], $a->authData(false, 0x01))];
        yield 'wrong user handle' => ['foreign_credential', static fn (SyntheticAuthenticator $a, string $c, string $h): string => $a->assertion($c, random_bytes(32))];
        yield 'extensions not a map' => ['extensions', static fn (SyntheticAuthenticator $a, string $c, string $h): string => $a->assertion($c, null, [], $a->authData(false, 0x01 | 0x04 | 0x80, Cbor::encode([1])))];
        yield 'unknown credential' => ['unknown_credential', static fn (SyntheticAuthenticator $a, string $c, string $h): string => $a->assertion($c, null, [], null, ['id' => Base64Url::encode(str_repeat('x', 32)), 'rawId' => Base64Url::encode(str_repeat('x', 32))])];
    }

    /** @param Closure(SyntheticAuthenticator, string, string): string $build */
    #[DataProvider('badAssertions')]
    public function test_assertion_checks_refuse_bad_input(string $reason, Closure $build): void
    {
        $user = $this->makeUser();
        $authenticator = new SyntheticAuthenticator;
        $this->register($user, $authenticator);
        $response = $build($authenticator, $this->challenge('reauth'), app(PasskeyStore::class)->handle($user));
        $this->assertFailure($reason, fn (): mixed => app(Verifier::class)->assert($this->session, 'reauth', $response, $user));
    }

    public function test_extensions_after_authenticator_data_are_parsed_and_ignored(): void
    {
        $user = $this->makeUser();
        $authenticator = new SyntheticAuthenticator;
        $this->register($user, $authenticator);
        $response = $authenticator->assertion($this->challenge('reauth'), null, [], $authenticator->authData(false, 0x01 | 0x04 | 0x80, Cbor::map([['credProtect', 2]])));
        $this->assertSame($user->id, app(Verifier::class)->assert($this->session, 'reauth', $response, $user)->user->id);
    }

    public function test_login_needs_a_passwordless_credential_and_its_handle(): void
    {
        $user = $this->makeUser();
        $device = new SyntheticAuthenticator;
        $this->register($user, $device);
        $handle = app(PasskeyStore::class)->handle($user);
        $this->assertFailure('user_handle', fn (): mixed => app(Verifier::class)->assert($this->session, 'login', $device->assertion($this->challenge('login'), $handle), null));

        $synced = new SyntheticAuthenticator(CoseKey::EDDSA);
        $this->register($user, $synced, true);
        $this->assertFailure('user_handle', fn (): mixed => app(Verifier::class)->assert($this->session, 'login', $synced->assertion($this->challenge('login'), null), null));
        $this->assertFailure('user_handle', fn (): mixed => app(Verifier::class)->assert($this->session, 'login', $synced->assertion($this->challenge('login'), random_bytes(32)), null));
    }

    public function test_another_users_credential_is_refused_for_the_session_user(): void
    {
        $alice = $this->makeUser();
        $bob = $this->makeUser('bob_02');
        $device = new SyntheticAuthenticator;
        $this->register($bob, $device);
        $this->assertFailure('foreign_credential', fn (): mixed => app(Verifier::class)->assert($this->session, 'second_factor', $device->assertion($this->challenge('second_factor'), null), $alice));
        $this->assertFailure('foreign_credential', fn (): mixed => app(Verifier::class)->assert($this->session, 'second_factor', $device->assertion($this->challenge('second_factor'), null), null));
    }

    public function test_a_counter_regression_suspends_the_credential(): void
    {
        $user = $this->makeUser();
        $device = new SyntheticAuthenticator;
        $passkey = $this->register($user, $device);
        $device->signCount = 7;
        app(Verifier::class)->assert($this->session, 'reauth', $device->assertion($this->challenge('reauth'), null), $user);
        $clone = clone $device;
        $clone->signCount = 4;
        $this->assertFailure('counter_regression', fn (): mixed => app(Verifier::class)->assert($this->session, 'reauth', $clone->assertion($this->challenge('reauth'), null), $user));
        $this->assertNotNull($this->dbValue('SELECT suspended_at::text FROM user_passkeys WHERE id = ?', [$passkey->id]));
        $this->assertFailure('suspended', fn (): mixed => app(Verifier::class)->assert($this->session, 'reauth', $device->assertion($this->challenge('reauth'), null), $user));
        $this->assertFalse(app(PasskeyStore::class)->hasActive($user->id));
    }

    public function test_only_the_key_holder_learns_that_a_passkey_is_suspended(): void
    {
        $user = $this->makeUser();
        $device = new SyntheticAuthenticator;
        $passkey = $this->register($user, $device, true);
        app(PasskeyStore::class)->suspend($passkey->id);
        $handle = app(PasskeyStore::class)->handle($user);
        $forged = $device->assertion($this->challenge('login'), $handle, [], null, [], str_repeat("\x01", 64));
        $this->assertFailure('signature', fn (): mixed => app(Verifier::class)->assert($this->session, 'login', $forged, null));
        $this->assertFailure('signature', fn (): mixed => app(Verifier::class)->assert($this->session, 'reauth', $device->assertion($this->challenge('reauth'), null, [], null, [], str_repeat("\x02", 64)), $user));
        $this->assertFailure('suspended', fn (): mixed => app(Verifier::class)->assert($this->session, 'login', $device->assertion($this->challenge('login'), $handle), null));
    }

    public function test_zero_counters_stay_zero_and_a_banned_user_is_refused(): void
    {
        $user = $this->makeUser();
        $device = new SyntheticAuthenticator;
        $this->register($user, $device);
        $device->signCount = -1;
        app(Verifier::class)->assert($this->session, 'reauth', $device->assertion($this->challenge('reauth'), null), $user);
        $device->signCount = -1;
        app(Verifier::class)->assert($this->session, 'reauth', $device->assertion($this->challenge('reauth'), null), $user);
        $this->assertSame(0, (int) $this->dbValue('SELECT sign_count FROM user_passkeys'));

        $admin = $this->makeUser('admin_one', 'admin');
        DB::update("UPDATE users SET banned_at = now(), banned_by = ?, ban_reason = 'spam' WHERE id = ?", [$admin->id, $user->id]);
        $fresh = User::query()->find($user->id);
        $this->assertInstanceOf(User::class, $fresh);
        $this->assertFailure('banned', fn (): mixed => app(Verifier::class)->assert($this->session, 'reauth', $device->assertion($this->challenge('reauth'), null), $fresh));
    }

    public function test_small_order_points_are_all_refused(): void
    {
        foreach ([
            '0100000000000000000000000000000000000000000000000000000000000000',
            'ecffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f',
            '0000000000000000000000000000000000000000000000000000000000000080',
            '26e8958fc2b227b045c3f489f2ef98f0d5dfac05d3c63339b13802886d53fc85',
            'c7176a703d4dd84fba3c0b760d10670f2a2053fa2c39ccc64ec7fd7792ac03fa',
            'edffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff',
        ] as $hex) {
            $this->assertTrue(CoseKey::smallOrder((string) hex2bin($hex)), $hex);
        }
        $this->assertFalse(CoseKey::smallOrder(sodium_crypto_sign_publickey(sodium_crypto_sign_keypair())));
    }

    private function challenge(string $purpose): string
    {
        return app(PasskeyChallenges::class)->issue($this->session, [$purpose]);
    }

    private function register(User $user, SyntheticAuthenticator $authenticator, bool $passwordless = false): Passkey
    {
        return app(Passkeys::class)->register(
            $this->session,
            $user,
            $authenticator->registration($this->challenge('register'), [], null, [], $passwordless ? true : null),
            'device',
            $passwordless,
        )['passkey'];
    }

    /** @param Closure(): mixed $call */
    private function assertFailure(string $reason, Closure $call): void
    {
        try {
            $call();
        } catch (PasskeyFailure $failure) {
            $this->assertSame($reason, $failure->reason);

            return;
        }
        $this->fail('expected the passkey check '.$reason.' to fail');
    }
}

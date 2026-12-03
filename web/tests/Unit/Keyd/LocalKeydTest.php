<?php

declare(strict_types=1);

namespace Tests\Unit\Keyd;

use App\Core\MisconfiguredService;
use App\Keyd\Domain;
use App\Keyd\KeyCache;
use App\Keyd\KeydUnavailable;
use App\Keyd\LocalKeyd;
use App\Keyd\Purpose as KeyPurpose;
use App\Keyd\WrappedKey;
use App\Providers\AppServiceProvider;
use App\Seal\EpochSeals;
use App\Seal\Purpose;
use App\Seal\Tags;
use Carbon\CarbonImmutable;
use Tests\TestCase;

final class LocalKeydTest extends TestCase
{
    protected function tearDown(): void
    {
        CarbonImmutable::setTestNow();
        parent::tearDown();
    }

    public function test_wrapped_keys_open_only_for_their_domain_object_and_generation(): void
    {
        $keyd = $this->keyd();
        $created = $keyd->newDataKey(Domain::User->value, '0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b');
        $wrapped = $created->wrapped;
        $this->assertSame(81, mb_strlen($wrapped->wrapped, '8bit'));
        $this->assertSame($created->bytes(), $keyd->unwrap([$wrapped])[0]?->bytes());
        $moved = [
            new WrappedKey(Domain::Audit->value, $wrapped->ref, $wrapped->wrapped),
            new WrappedKey(Domain::User->value, '0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5c', $wrapped->wrapped),
            new WrappedKey(Domain::User->value, $wrapped->ref, mb_substr($wrapped->wrapped, 0, 5, '8bit').pack('N', 2).mb_substr($wrapped->wrapped, 9, null, '8bit')),
        ];
        $this->assertSame([null, null, null], $keyd->unwrap($moved));
        $independent = sodium_crypto_aead_xchacha20poly1305_ietf_decrypt(
            mb_substr($wrapped->wrapped, 33, null, '8bit'),
            'DXW1'."\x01".pack('N', 1).chr(0x20).chr(36).$wrapped->ref,
            mb_substr($wrapped->wrapped, 9, 24, '8bit'),
            hash_hkdf('sha256', hash_hkdf('sha256', (string) hex2bin(self::KEYD_SEED_HEX), 32, "doxland-local-keyd-v1 kek\0".pack('N', 1)), 32, "doxland-keyd-v1 wrap\0"),
        );
        $this->assertSame($created->bytes(), $independent);
    }

    public function test_rotation_rewraps_and_retired_generations_are_refused(): void
    {
        $keyd = $this->keyd();
        $old = $keyd->newDataKey(Domain::User->value, 'user-a');
        $this->assertSame(2, $keyd->rotate());
        $rewrapped = $keyd->rewrap([$old->wrapped])[0];
        $this->assertNotNull($rewrapped);
        $this->assertSame(2, $rewrapped->generation());
        $this->assertSame($old->bytes(), $keyd->unwrap([$rewrapped])[0]?->bytes());
        $keyd->retire(1);
        $this->assertSame([null], $keyd->unwrap([$old->wrapped]));
        $this->assertSame(2, $keyd->newDataKey(Domain::User->value, 'user-b')->wrapped->generation());
    }

    public function test_sealed_and_out_of_range_requests_fail_closed(): void
    {
        $keyd = $this->keyd();
        $keyd->seal();
        $this->assertFalse($keyd->hello()->unsealed);
        foreach ([
            fn (): mixed => $keyd->newDataKey(Domain::User->value, 'user-a'),
            fn (): mixed => $keyd->purposeKey(KeyPurpose::WebLogin, 0),
        ] as $attempt) {
            try {
                $attempt();
                $this->fail('a sealed service answered');
            } catch (KeydUnavailable $failure) {
                $this->assertTrue($failure->isSealed());
            }
        }
        $keyd->unseal();
        foreach ([0x01, 0x1F, 0x40, 0x60] as $domain) {
            try {
                $keyd->newDataKey($domain, 'x');
                $this->fail('a foreign domain was served');
            } catch (KeydUnavailable $failure) {
                $this->assertSame('denied', $failure->reason);
            }
        }
    }

    public function test_epoch_keys_exist_for_the_current_and_previous_epoch_only(): void
    {
        CarbonImmutable::setTestNow(CarbonImmutable::parse('2026-11-04T10:30:00Z'));
        $keyd = $this->keyd();
        $day = intdiv(CarbonImmutable::now()->getTimestamp(), 86400);
        $current = $keyd->purposeKey(KeyPurpose::Ip, 0);
        $this->assertSame($day, $current?->version);
        $this->assertNotNull($keyd->purposeKey(KeyPurpose::Ip, $day - 1));
        $this->assertNull($keyd->purposeKey(KeyPurpose::Ip, $day - 2));
        $this->assertNull($keyd->purposeKey(KeyPurpose::Ip, $day + 1));
        $this->assertSame(($day + 2) * 86400, $current->notAfter);
        $this->assertNotSame($current->bytes(), $keyd->purposeKey(KeyPurpose::WebSession, 0)?->bytes());
        $this->assertSame(1, $keyd->purposeKey(KeyPurpose::WebLogin, 0)?->version);
        $this->assertNull($keyd->purposeKey(KeyPurpose::WebLogin, 2));
    }

    public function test_epoch_seals_open_for_one_epoch_more_and_bind_their_row(): void
    {
        CarbonImmutable::setTestNow(CarbonImmutable::parse('2026-11-04T23:59:00Z'));
        $seals = new EpochSeals(new KeyCache($this->keyd()));
        $value = $seals->seal(Purpose::Session, 'session-id-1', '{"a":1}');
        $this->assertMatchesRegularExpression('/\A[0-9]+\.[A-Za-z0-9_-]+\z/', $value);
        $this->assertStringNotContainsString('"a"', $value);
        $this->assertSame('{"a":1}', $seals->open(Purpose::Session, 'session-id-1', $value));
        $this->assertNull($seals->open(Purpose::Session, 'session-id-2', $value));
        $this->assertNull($seals->open(Purpose::Cache, 'session-id-1', $value));
        CarbonImmutable::setTestNow(CarbonImmutable::parse('2026-11-05T12:00:00Z'));
        $this->assertSame('{"a":1}', (new EpochSeals(new KeyCache($this->keyd())))->open(Purpose::Session, 'session-id-1', $value));
        CarbonImmutable::setTestNow(CarbonImmutable::parse('2026-11-06T00:00:01Z'));
        $this->assertNull((new EpochSeals(new KeyCache($this->keyd())))->open(Purpose::Session, 'session-id-1', $value));
        foreach (['', 'x', '1.', '99999999999.'.str_repeat('A', 80), str_repeat('9', 5).'.'.str_repeat('*', 80)] as $garbage) {
            $this->assertNull($seals->open(Purpose::Session, 'session-id-1', $garbage));
        }
    }

    public function test_keyed_tags(): void
    {
        CarbonImmutable::setTestNow(CarbonImmutable::parse('2026-11-04T10:00:00Z'));
        $tags = new Tags(new KeyCache($this->keyd()));
        $user = '0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b';
        $proof = str_repeat("\x07", 32);
        $verifier = $tags->verifier($user, $proof);
        $login = $this->keyd()->purposeKey(KeyPurpose::WebLogin, 0);
        $this->assertNotNull($login);
        $expected = hash_hmac(
            'sha256',
            "doxland-account-v1 verifier\0".hex2bin('0199a2b41c3d7e5f8a9b0c1d2e3f4a5b').$proof,
            hash_hkdf('sha256', $login->bytes(), 32, "doxland-web.login-v1 verifier\0"),
            true,
        );
        $this->assertSame($expected, $verifier);
        $this->assertNotSame($verifier, $tags->verifier('0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5c', $proof));
        $this->assertSame(16, mb_strlen($tags->username('Alice'), '8bit'));
        $this->assertSame($tags->username('alice'), $tags->username('ALICE'));
        $this->assertSame($tags->ip('2001:db8:1:2:3::1'), $tags->ip('2001:db8:1:2:ffff::9'));
        $this->assertNotSame($tags->ip('2001:db8:1:2::1'), $tags->ip('2001:db8:1:3::1'));
        $this->assertSame($tags->ip('198.51.100.7'), $tags->ip('::ffff:198.51.100.7'));
        $ip = $this->keyd()->purposeKey(KeyPurpose::Ip, 0);
        $this->assertNotNull($ip);
        $this->assertSame(mb_substr(hash_hmac('sha256', "doxland-ip-v1\0".'198.51.100.7', $ip->bytes(), true), 0, 16, '8bit'), $tags->ip('198.51.100.7'));
        $today = $tags->ip('198.51.100.7');
        CarbonImmutable::setTestNow(CarbonImmutable::parse('2026-11-05T10:00:00Z'));
        $this->assertNotSame($today, (new Tags(new KeyCache($this->keyd())))->ip('198.51.100.7'));
        $this->assertSame(64, mb_strlen($tags->throttleKey('login', 'alice'), '8bit'));
        $this->assertStringNotContainsString(bin2hex($login->bytes()), print_r($tags, true));
    }

    public function test_the_local_service_is_refused_in_production(): void
    {
        $this->expectException(MisconfiguredService::class);
        new LocalKeyd(random_bytes(32), 'production');
    }

    public function test_only_local_and_testing_may_run_without_the_key_service(): void
    {
        $environments = ['production', 'prod', 'staging', 'qa', ''];
        $refused = [];
        foreach ($environments as $environment) {
            try {
                AppServiceProvider::keyd(null, $environment);
            } catch (MisconfiguredService) {
                $refused[] = 'provider '.$environment;
            }
            try {
                new LocalKeyd(random_bytes(32), $environment);
            } catch (MisconfiguredService) {
                $refused[] = 'local '.$environment;
            }
        }
        $this->assertCount(2 * count($environments), $refused);
        $this->assertInstanceOf(LocalKeyd::class, AppServiceProvider::keyd('', 'testing'));
    }
}

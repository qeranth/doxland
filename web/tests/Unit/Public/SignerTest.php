<?php

declare(strict_types=1);

namespace Tests\Unit\Public;

use App\Core\Actor;
use App\Core\MisconfiguredService;
use App\Core\Signer;
use InvalidArgumentException;
use PHPUnit\Framework\Attributes\DataProvider;
use PHPUnit\Framework\TestCase;

final class SignerTest extends TestCase
{
    /** @return array<string, mixed> */
    private static function vectors(): array
    {
        $raw = file_get_contents(__DIR__.'/../../../../docs/vectors/hmac.json');
        self::assertIsString($raw);
        $decoded = json_decode($raw, true, 64, JSON_THROW_ON_ERROR);
        self::assertIsArray($decoded);
        $out = [];
        foreach ($decoded as $key => $value) {
            $out[(string) $key] = $value;
        }

        return $out;
    }

    /** @return iterable<string, array{0: array<string, string>}> */
    public static function requests(): iterable
    {
        $vectors = self::vectors();
        self::assertIsArray($vectors['requests']);
        foreach ($vectors['requests'] as $request) {
            self::assertIsArray($request);
            $row = [];
            foreach ($request as $key => $value) {
                $row[(string) $key] = is_string($value) ? $value : '';
            }
            yield $row['name'] => [$row];
        }
    }

    /** @param array<string, string> $v */
    #[DataProvider('requests')]
    public function test_canonical_query_matches_vector(array $v): void
    {
        $this->assertSame($v['canonical_query'], Signer::canonicalQuery($v['query']));
    }

    /** @param array<string, string> $v */
    #[DataProvider('requests')]
    public function test_canonical_string_and_signature_match_vector(array $v): void
    {
        $canonical = Signer::canonicalString(
            $v['method'], $v['path'], Signer::canonicalQuery($v['query']), $v['timestamp'], $v['nonce'],
            $v['key_id'], $v['actor'], $v['actor_name'], $v['client_ip'], $v['body'],
        );
        $this->assertSame($v['canonical'], $canonical);
        $this->assertSame($v['body_sha256'], hash('sha256', $v['body']));
        $key = hex2bin($v['key_hex']);
        $this->assertIsString($key);
        $this->assertSame($v['signature'], hash_hmac('sha256', $canonical, $key));
    }

    /** @param array<string, string> $v */
    #[DataProvider('requests')]
    public function test_signer_headers_reproduce_web_vectors(array $v): void
    {
        if (! str_starts_with($v['key_id'], 'web-')) {
            $this->expectException(MisconfiguredService::class);
        }
        $signer = Signer::fromConfig($v['key_id'], $v['key_hex']);
        $actor = $v['actor'] === 'anon'
            ? Actor::anonymous($v['client_ip'])
            : Actor::user(explode(':', $v['actor'])[1], explode(':', $v['actor'])[2], $v['actor_name'], $v['client_ip']);
        $headers = $signer->headers($v['method'], $v['path'], $v['query'], $v['body'], $actor, (int) $v['timestamp'], $v['nonce']);

        $this->assertSame($v['signature'], $headers['X-Doxland-Signature']);
        $this->assertSame($v['key_id'], $headers['X-Doxland-Key-Id']);
        $this->assertSame($v['timestamp'], $headers['X-Doxland-Timestamp']);
        $this->assertSame($v['nonce'], $headers['X-Doxland-Nonce']);
        $this->assertSame($v['actor'], $headers['X-Doxland-Actor']);
        $this->assertSame($v['actor_name'], $headers['X-Doxland-Actor-Name']);
        $this->assertSame($v['client_ip'], $headers['X-Doxland-Client-Ip']);
    }

    public function test_every_signed_field_changes_the_signature(): void
    {
        $signer = Signer::fromConfig('web-1', str_repeat('ab', 32));
        $actor = Actor::anonymous('203.0.113.7');
        $base = $signer->headers('GET', '/internal/v1/archive', 'limit=50', '', $actor, 1793426600, 'EBESExQVFhcYGRobHB0eHw');
        $variants = [
            $signer->headers('POST', '/internal/v1/archive', 'limit=50', '', $actor, 1793426600, 'EBESExQVFhcYGRobHB0eHw'),
            $signer->headers('GET', '/internal/v1/archivf', 'limit=50', '', $actor, 1793426600, 'EBESExQVFhcYGRobHB0eHw'),
            $signer->headers('GET', '/internal/v1/archive', 'limit=51', '', $actor, 1793426600, 'EBESExQVFhcYGRobHB0eHw'),
            $signer->headers('GET', '/internal/v1/archive', 'limit=50', 'x', $actor, 1793426600, 'EBESExQVFhcYGRobHB0eHw'),
            $signer->headers('GET', '/internal/v1/archive', 'limit=50', '', $actor, 1793426601, 'EBESExQVFhcYGRobHB0eHw'),
            $signer->headers('GET', '/internal/v1/archive', 'limit=50', '', $actor, 1793426600, 'EBESExQVFhcYGRobHB0eHx'),
            $signer->headers('GET', '/internal/v1/archive', 'limit=50', '', Actor::anonymous('203.0.113.8'), 1793426600, 'EBESExQVFhcYGRobHB0eHw'),
            $signer->headers('GET', '/internal/v1/archive', 'limit=50', '', Actor::user('0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b', 'user', 'alice_01', '203.0.113.7'), 1793426600, 'EBESExQVFhcYGRobHB0eHw'),
            Signer::fromConfig('web-2', str_repeat('ab', 32))->headers('GET', '/internal/v1/archive', 'limit=50', '', $actor, 1793426600, 'EBESExQVFhcYGRobHB0eHw'),
            Signer::fromConfig('web-1', str_repeat('ac', 32))->headers('GET', '/internal/v1/archive', 'limit=50', '', $actor, 1793426600, 'EBESExQVFhcYGRobHB0eHw'),
        ];
        foreach ($variants as $variant) {
            $this->assertNotSame($base['X-Doxland-Signature'], $variant['X-Doxland-Signature']);
        }
    }

    public function test_canonical_query_rules(): void
    {
        $this->assertSame('', Signer::canonicalQuery(''));
        $this->assertSame('a=&b=1', Signer::canonicalQuery('b=1&&a'));
        $this->assertSame('q=a%2Bb', Signer::canonicalQuery('q=a+b'));
        $this->assertSame('q=a%20b', Signer::canonicalQuery('q=a%20b'));
        $this->assertSame('q=%C5%9F', Signer::canonicalQuery('q=%c5%9f'));
        $this->assertSame('k=a%3Db', Signer::canonicalQuery('k=a=b'));
    }

    public function test_canonical_query_rejects_duplicates_bad_escapes_and_bad_utf8(): void
    {
        foreach (['a=1&a=2', 'a=%zz', 'a=%4', 'a=%ff'] as $raw) {
            try {
                Signer::canonicalQuery($raw);
                $this->fail('accepted '.$raw);
            } catch (InvalidArgumentException) {
                $this->addToAssertionCount(1);
            }
        }
    }

    public function test_configuration_fails_closed_and_never_leaks_the_key(): void
    {
        foreach ([[null, str_repeat('ab', 32)], ['scanner-1', str_repeat('ab', 32)], ['web-1', null], ['web-1', 'short'], ['web-1', str_repeat('AB', 32)]] as [$id, $key]) {
            try {
                Signer::fromConfig($id, $key);
                $this->fail('accepted configuration');
            } catch (MisconfiguredService $exception) {
                $this->assertStringNotContainsString(str_repeat('ab', 32), $exception->getMessage());
            }
        }
        $signer = Signer::fromConfig('web-1', str_repeat('ab', 32));
        $this->assertStringNotContainsString("\xab\xab", print_r($signer, true));
        $this->assertStringContainsString('<redacted>', print_r($signer, true));
    }

    public function test_nonces_are_random_and_well_formed(): void
    {
        $a = Signer::newNonce();
        $b = Signer::newNonce();
        $this->assertMatchesRegularExpression('/\A[A-Za-z0-9_-]{22}\z/', $a);
        $this->assertNotSame($a, $b);
    }
}

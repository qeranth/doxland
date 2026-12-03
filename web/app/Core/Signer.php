<?php

declare(strict_types=1);

namespace App\Core;

use App\Support\PageId;
use InvalidArgumentException;

final class Signer
{
    public const ALGORITHM = 'DOXLAND-HMAC-SHA256';

    public const PAY_ALGORITHM = 'DOXLAND-PAY-HMAC-SHA256';

    public const TG_ALGORITHM = 'DOXLAND-TG-HMAC-SHA256';

    public const ALGORITHMS = [self::ALGORITHM, self::PAY_ALGORITHM, self::TG_ALGORITHM];

    private const KEY_ID = '/\Aweb-[0-9]{1,4}\z/';

    public function __construct(
        private readonly string $keyId,
        #[\SensitiveParameter] private readonly string $key,
        private readonly string $algorithm = self::ALGORITHM,
        string $variable = 'INTERNAL_HMAC_KEY',
    ) {
        if (! in_array($algorithm, self::ALGORITHMS, true)) {
            throw new MisconfiguredService($variable);
        }
        if (preg_match(self::KEY_ID, $keyId) !== 1) {
            throw new MisconfiguredService($variable.'_ID');
        }
        if (mb_strlen($key, '8bit') !== 32) {
            throw new MisconfiguredService($variable);
        }
    }

    public static function fromConfig(mixed $keyId, #[\SensitiveParameter] mixed $hexKey, string $algorithm = self::ALGORITHM, string $variable = 'INTERNAL_HMAC_KEY'): self
    {
        if (! is_string($keyId)) {
            throw new MisconfiguredService($variable.'_ID');
        }

        return new self($keyId, HexKey::decode($hexKey, $variable), $algorithm, $variable);
    }

    public function keyId(): string
    {
        return $this->keyId;
    }

    public function algorithm(): string
    {
        return $this->algorithm;
    }

    public function sharesKeyWith(self $other): bool
    {
        return hash_equals($this->key, $other->key);
    }

    /** @return array<string, string> */
    public function headers(
        string $method,
        string $path,
        string $rawQuery,
        string $body,
        Actor $actor,
        ?int $timestamp = null,
        ?string $nonce = null,
        ?string $page = null,
    ): array {
        $timestamp = (string) ($timestamp ?? time());
        $nonce ??= self::newNonce();
        if (preg_match('/\A[A-Za-z0-9_-]{22}\z/', $nonce) !== 1) {
            throw new InvalidArgumentException('Invalid nonce.');
        }
        if ($page !== null && ($this->algorithm !== self::ALGORITHM || preg_match(PageId::PATTERN, $page) !== 1 || $actor->service !== null)) {
            throw new InvalidArgumentException('A page id is sent only by web on user and anonymous calls to core.');
        }
        $canonical = self::canonicalString(
            $method,
            $path,
            self::canonicalQuery($rawQuery),
            $timestamp,
            $nonce,
            $this->keyId,
            $actor->header(),
            $actor->nameHeader(),
            $actor->clientIp,
            $body,
            $this->algorithm,
            $page,
        );

        $headers = [
            'X-Doxland-Key-Id' => $this->keyId,
            'X-Doxland-Timestamp' => $timestamp,
            'X-Doxland-Nonce' => $nonce,
            'X-Doxland-Actor' => $actor->header(),
            'X-Doxland-Actor-Name' => $actor->nameHeader(),
            'X-Doxland-Client-Ip' => $actor->clientIp,
            'X-Doxland-Signature' => $this->signature($canonical),
        ];
        if ($page !== null) {
            $headers[PageId::HEADER] = $page;
        }

        return $headers;
    }

    public function signature(string $canonical): string
    {
        return hash_hmac('sha256', $canonical, $this->key);
    }

    public function verify(string $canonical, string $signature): bool
    {
        return hash_equals($this->signature($canonical), $signature);
    }

    public static function canonicalString(
        string $method,
        string $path,
        string $canonicalQuery,
        string $timestamp,
        string $nonce,
        string $keyId,
        string $actor,
        string $actorName,
        string $clientIp,
        string $body,
        string $algorithm = self::ALGORITHM,
        ?string $page = null,
    ): string {
        if (! in_array($algorithm, self::ALGORITHMS, true)) {
            throw new InvalidArgumentException('Unknown signing algorithm.');
        }
        $lines = [
            $algorithm,
            mb_strtoupper($method),
            $path,
            $canonicalQuery,
            $timestamp,
            $nonce,
            $keyId,
            $actor,
            $actorName,
            $clientIp,
            hash('sha256', $body),
        ];
        if ($page !== null) {
            $lines[] = $page;
        }

        return implode("\n", $lines);
    }

    public static function canonicalQuery(string $raw): string
    {
        $pairs = [];
        $seen = [];
        foreach (explode('&', $raw) as $part) {
            if ($part === '') {
                continue;
            }
            $position = mb_strpos($part, '=', 0, '8bit');
            $key = self::decodeComponent($position === false ? $part : mb_substr($part, 0, $position, '8bit'));
            $value = self::decodeComponent($position === false ? '' : mb_substr($part, $position + 1, null, '8bit'));
            if (isset($seen[$key])) {
                throw new InvalidArgumentException('Duplicate query key.');
            }
            $seen[$key] = true;
            $pairs[] = [rawurlencode($key), rawurlencode($value)];
        }
        usort($pairs, static fn (array $a, array $b): int => strcmp($a[0], $b[0]) ?: strcmp($a[1], $b[1]));

        return implode('&', array_map(static fn (array $pair): string => $pair[0].'='.$pair[1], $pairs));
    }

    public static function newNonce(): string
    {
        return rtrim(strtr(base64_encode(random_bytes(16)), '+/', '-_'), '=');
    }

    /** @return array<string, string> */
    public function __debugInfo(): array
    {
        return ['keyId' => $this->keyId, 'key' => '<redacted>', 'algorithm' => $this->algorithm];
    }

    private static function decodeComponent(string $component): string
    {
        if (preg_match('/%(?![0-9A-Fa-f]{2})/', $component) === 1) {
            throw new InvalidArgumentException('Invalid percent escape in query.');
        }
        $decoded = rawurldecode($component);
        if (! mb_check_encoding($decoded, 'UTF-8')) {
            throw new InvalidArgumentException('Query is not valid UTF-8.');
        }

        return $decoded;
    }
}

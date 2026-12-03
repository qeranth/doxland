<?php

declare(strict_types=1);

namespace App\Auth\WebAuthn;

final readonly class CoseKey
{
    public const EDDSA = -8;

    public const ES256 = -7;

    public const RS256 = -257;

    public const ALGORITHMS = [self::EDDSA, self::ES256, self::RS256];

    private const ED25519_PREFIX = '302a300506032b6570032100';

    private const P256_PREFIX = '3059301306072a8648ce3d020106082a8648ce3d030107034200';

    private const SMALL_ORDER = [
        '0000000000000000000000000000000000000000000000000000000000000000',
        '0100000000000000000000000000000000000000000000000000000000000000',
        '26e8958fc2b227b045c3f489f2ef98f0d5dfac05d3c63339b13802886d53fc05',
        'c7176a703d4dd84fba3c0b760d10670f2a2053fa2c39ccc64ec7fd7792ac037a',
        'ecffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f',
        'edffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f',
        'eeffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f',
    ];

    private function __construct(
        public int $algorithm,
        public string $spki,
    ) {}

    public static function fromCbor(mixed $value): self
    {
        if (! $value instanceof CborMap) {
            throw new PasskeyFailure('cose_shape');
        }
        $algorithm = $value->get(3);

        $key = match (true) {
            $algorithm === self::EDDSA && $value->hasExactly([1, 3, -1, -2]) => self::ed25519($value),
            $algorithm === self::ES256 && $value->hasExactly([1, 3, -1, -2, -3]) => self::p256($value),
            $algorithm === self::RS256 && $value->hasExactly([1, 3, -1, -2]) => self::rsa($value),
            default => throw new PasskeyFailure('cose_algorithm'),
        };
        if (openssl_pkey_get_public(self::pem($key->spki)) === false) {
            throw new PasskeyFailure('cose_key');
        }

        return $key;
    }

    public static function pem(string $spki): string
    {
        return "-----BEGIN PUBLIC KEY-----\n".chunk_split(base64_encode($spki), 64, "\n")."-----END PUBLIC KEY-----\n";
    }

    public static function ed25519Raw(string $spki): ?string
    {
        $prefix = (string) hex2bin(self::ED25519_PREFIX);
        if (mb_strlen($spki, '8bit') !== 44 || ! str_starts_with($spki, $prefix)) {
            return null;
        }

        return mb_substr($spki, 12, 32, '8bit');
    }

    public static function smallOrder(string $point): bool
    {
        if (mb_strlen($point, '8bit') !== 32) {
            return true;
        }
        $masked = mb_substr($point, 0, 31, '8bit').chr(ord($point[31]) & 0x7F);

        return in_array(bin2hex($masked), self::SMALL_ORDER, true);
    }

    private static function ed25519(CborMap $map): self
    {
        $x = $map->bytes(-2);
        if ($map->int(1) !== 1 || $map->int(-1) !== 6 || mb_strlen($x, '8bit') !== 32 || self::smallOrder($x)) {
            throw new PasskeyFailure('cose_key');
        }

        return new self(self::EDDSA, hex2bin(self::ED25519_PREFIX).$x);
    }

    private static function p256(CborMap $map): self
    {
        $x = $map->bytes(-2);
        $y = $map->bytes(-3);
        if ($map->int(1) !== 2 || $map->int(-1) !== 1 || mb_strlen($x, '8bit') !== 32 || mb_strlen($y, '8bit') !== 32) {
            throw new PasskeyFailure('cose_key');
        }

        return new self(self::ES256, hex2bin(self::P256_PREFIX)."\x04".$x.$y);
    }

    private static function rsa(CborMap $map): self
    {
        $n = $map->bytes(-1);
        $e = $map->bytes(-2);
        $size = mb_strlen($n, '8bit');
        if ($map->int(1) !== 3 || $size < 256 || $size > 512 || ord($n[0]) === 0 || $e !== "\x01\x00\x01") {
            throw new PasskeyFailure('cose_key');
        }
        $modulus = ord($n[0]) >= 0x80 ? "\x00".$n : $n;
        $rsaKey = self::der(0x30, self::der(0x02, $modulus).self::der(0x02, $e));
        $algorithm = self::der(0x30, self::der(0x06, (string) hex2bin('2a864886f70d010101')).self::der(0x05, ''));

        return new self(self::RS256, self::der(0x30, $algorithm.self::der(0x03, "\x00".$rsaKey)));
    }

    private static function der(int $tag, string $content): string
    {
        $length = mb_strlen($content, '8bit');
        if ($length < 0x80) {
            return chr($tag).chr($length).$content;
        }
        $bytes = ltrim(pack('N', $length), "\x00");

        return chr($tag).chr(0x80 | mb_strlen($bytes, '8bit')).$bytes.$content;
    }
}

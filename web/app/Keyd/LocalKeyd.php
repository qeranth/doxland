<?php

declare(strict_types=1);

namespace App\Keyd;

use App\Core\MisconfiguredService;
use Carbon\CarbonImmutable;
use SensitiveParameter;
use SodiumException;

final class LocalKeyd implements Keyd
{
    public const PRINCIPAL = 2;

    public const ENVIRONMENTS = ['local', 'testing'];

    private bool $unsealed = true;

    private int $current = 1;

    /** @var list<int> */
    private array $retired = [];

    /** @var array<string, int> */
    private array $usage = [];

    private ?string $seed;

    public function __construct(#[SensitiveParameter] string $seed, string $environment)
    {
        if (! in_array($environment, self::ENVIRONMENTS, true) || mb_strlen($seed, '8bit') !== 32 || $seed === str_repeat("\0", 32)) {
            throw new MisconfiguredService('DOXLAND_KEYD_SOCKET');
        }
        $this->seed = $seed;
    }

    public function hello(): Hello
    {
        $now = CarbonImmutable::now()->getTimestamp();

        return new Hello(
            $this->unsealed,
            self::PRINCIPAL,
            $this->current,
            $this->current + count($this->retired),
            Purpose::Ip->epochAt($now),
            Purpose::WebCache->epochAt($now),
        );
    }

    public function newDataKey(int $domain, string $ref): DataKey
    {
        $this->requireUnsealed();
        self::requireDomain($domain);
        $dek = random_bytes(32);
        $wrapped = $this->wrap($this->current, $domain, $ref, $dek);
        $key = new DataKey($dek, new WrappedKey($domain, $ref, $wrapped));
        sodium_memzero($dek);

        return $key;
    }

    public function unwrap(array $keys): array
    {
        $this->requireUnsealed();
        $out = [];
        foreach ($keys as $key) {
            self::requireDomain($key->domain);
            $dek = $this->open($key);
            $out[] = $dek === null ? null : new DataKey($dek, $key);
            if ($dek !== null) {
                sodium_memzero($dek);
            }
        }

        return $out;
    }

    public function rewrap(array $keys): array
    {
        $this->requireUnsealed();
        $out = [];
        foreach ($keys as $key) {
            self::requireDomain($key->domain);
            $dek = $this->open($key);
            if ($dek === null) {
                $out[] = null;

                continue;
            }
            $out[] = new WrappedKey($key->domain, $key->ref, $this->wrap($this->current, $key->domain, $key->ref, $dek));
            sodium_memzero($dek);
        }

        return $out;
    }

    public function purposeKey(Purpose $purpose, int $version): ?PurposeKey
    {
        $this->requireUnsealed();
        $length = $purpose->epochSeconds();
        if ($length === null) {
            if ($version !== 0 && $version !== 1) {
                return null;
            }

            return new PurposeKey($purpose, 1, $this->derive("purpose\0".chr($purpose->value).pack('N', 1)), 0);
        }
        $epoch = $purpose->epochAt(CarbonImmutable::now()->getTimestamp());
        $version = $version === 0 ? $epoch : $version;
        if ($version !== $epoch && $version !== $epoch - 1) {
            return null;
        }

        return new PurposeKey($purpose, $version, $this->derive("purpose\0".chr($purpose->value).pack('N', $version)), ($version + 2) * $length);
    }

    public function reportUsage(int $generation, int $domain, int $rows): void
    {
        $this->requireUnsealed();
        self::requireDomain($domain);
        $this->usage[$generation.':'.$domain] = $rows;
    }

    public function seal(): void
    {
        $this->unsealed = false;
    }

    public function unseal(): void
    {
        $this->unsealed = true;
    }

    public function rotate(): int
    {
        return ++$this->current;
    }

    public function retire(int $generation): void
    {
        if ($generation < $this->current) {
            $this->retired[] = $generation;
        }
    }

    /** @return array<string, int> */
    public function usage(): array
    {
        return $this->usage;
    }

    public function __destruct()
    {
        if ($this->seed !== null) {
            sodium_memzero($this->seed);
        }
    }

    /** @return array<string, string> */
    public function __debugInfo(): array
    {
        return ['seed' => '<redacted>'];
    }

    public static function aad(int $generation, int $domain, string $ref): string
    {
        return WrappedKey::MAGIC."\x01".pack('N', $generation).chr($domain).chr(mb_strlen($ref, '8bit')).$ref;
    }

    public static function wrappingKey(#[SensitiveParameter] string $kek): string
    {
        return hash_hkdf('sha256', $kek, 32, "doxland-keyd-v1 wrap\0");
    }

    private function wrap(int $generation, int $domain, string $ref, #[SensitiveParameter] string $dek): string
    {
        $nonce = random_bytes(SODIUM_CRYPTO_AEAD_XCHACHA20POLY1305_IETF_NPUBBYTES);
        $key = self::wrappingKey($this->kek($generation));
        $sealed = sodium_crypto_aead_xchacha20poly1305_ietf_encrypt($dek, self::aad($generation, $domain, $ref), $nonce, $key);
        sodium_memzero($key);

        return WrappedKey::MAGIC."\x01".pack('N', $generation).$nonce.$sealed;
    }

    private function open(WrappedKey $key): ?string
    {
        $generation = $key->generation();
        if ($generation > $this->current || in_array($generation, $this->retired, true)) {
            return null;
        }
        $nonce = mb_substr($key->wrapped, 9, 24, '8bit');
        if ($nonce === str_repeat("\0", 24)) {
            return null;
        }
        $wrappingKey = self::wrappingKey($this->kek($generation));
        try {
            $dek = sodium_crypto_aead_xchacha20poly1305_ietf_decrypt(
                mb_substr($key->wrapped, 33, null, '8bit'),
                self::aad($generation, $key->domain, $key->ref),
                $nonce,
                $wrappingKey,
            );
        } catch (SodiumException) {
            $dek = false;
        }
        sodium_memzero($wrappingKey);

        return is_string($dek) && mb_strlen($dek, '8bit') === 32 ? $dek : null;
    }

    private function kek(int $generation): string
    {
        return $this->derive("kek\0".pack('N', $generation));
    }

    private function derive(string $info): string
    {
        return hash_hkdf('sha256', $this->seed ?? throw KeydUnavailable::sealed(), 32, 'doxland-local-keyd-v1 '.$info);
    }

    private function requireUnsealed(): void
    {
        if (! $this->unsealed) {
            throw KeydUnavailable::sealed();
        }
    }

    private static function requireDomain(int $domain): void
    {
        if ($domain < Domain::FIRST || $domain > Domain::LAST) {
            throw KeydUnavailable::of('denied');
        }
    }
}

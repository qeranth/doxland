<?php

declare(strict_types=1);

namespace App\Support\Integrity;

use Carbon\CarbonImmutable;
use DateTimeZone;
use JsonException;

final readonly class IntegrityManifest
{
    public const MAX_BYTES = 1_048_576;

    public const MAX_ASSETS = 2048;

    public const NEVER_MATCHES = 'sha384-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA';

    private const PATH = '#\A/build/assets/[A-Za-z0-9._-]{1,200}\z#';

    public const SRI = '#\Asha384-[A-Za-z0-9+/]{64}\z#';

    /** @param array<string, array{sha256: string, sri: string}> $assets */
    private function __construct(
        public string $version,
        public string $commit,
        public CarbonImmutable $builtAt,
        public array $assets,
        public string $digest,
        public bool $digestValid,
    ) {}

    public static function load(string $path): ?self
    {
        if (! is_file($path) || ! is_readable($path)) {
            return null;
        }
        $size = filesize($path);
        if ($size === false || $size < 2 || $size > self::MAX_BYTES) {
            return null;
        }
        $raw = file_get_contents($path);

        return is_string($raw) ? self::parse($raw) : null;
    }

    public static function parse(string $raw): ?self
    {
        try {
            $data = json_decode($raw, true, 8, JSON_THROW_ON_ERROR);
        } catch (JsonException) {
            return null;
        }
        if (! is_array($data) || array_is_list($data)) {
            return null;
        }
        $version = $data['version'] ?? null;
        $commit = $data['commit'] ?? null;
        $builtAt = $data['built_at'] ?? null;
        $digest = $data['digest'] ?? null;
        $assets = $data['assets'] ?? null;
        if (! is_string($version) || preg_match('/\A[0-9A-Za-z][0-9A-Za-z.+-]{0,63}\z/', $version) !== 1
            || ! is_string($commit) || preg_match('/\A[0-9a-f]{40}\z/', $commit) !== 1
            || ! is_string($builtAt) || preg_match('/\A[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(?:\.[0-9]{1,6})?Z\z/', $builtAt) !== 1
            || ! is_string($digest) || preg_match('/\A[0-9a-f]{64}\z/', $digest) !== 1
            || ! is_array($assets) || ! array_is_list($assets) || count($assets) > self::MAX_ASSETS) {
            return null;
        }
        $time = CarbonImmutable::createFromFormat(str_contains($builtAt, '.') ? 'Y-m-d\TH:i:s.u\Z' : 'Y-m-d\TH:i:s\Z', $builtAt, new DateTimeZone('UTC'));
        if (! $time instanceof CarbonImmutable) {
            return null;
        }
        $parsed = [];
        $lines = '';
        $previous = null;
        foreach ($assets as $asset) {
            if (! is_array($asset) || count($asset) !== 3) {
                return null;
            }
            $path = $asset['path'] ?? null;
            $sha256 = $asset['sha256'] ?? null;
            $sri = $asset['sri'] ?? null;
            if (! is_string($path) || preg_match(self::PATH, $path) !== 1 || str_contains($path, '..')
                || ! is_string($sha256) || preg_match('/\A[0-9a-f]{64}\z/', $sha256) !== 1
                || ! is_string($sri) || preg_match(self::SRI, $sri) !== 1
                || ($previous !== null && strcmp($previous, $path) >= 0)) {
                return null;
            }
            $previous = $path;
            $parsed[$path] = ['sha256' => $sha256, 'sri' => $sri];
            $lines .= $sha256.' '.$path."\n";
        }

        return new self($version, $commit, $time, $parsed, $digest, hash_equals($digest, hash('sha256', $lines)));
    }

    public function sri(string $path): ?string
    {
        return $this->assets[$path]['sri'] ?? null;
    }
}

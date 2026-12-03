<?php

declare(strict_types=1);

namespace App\Keyd;

use Carbon\CarbonImmutable;

final class KeyCache
{
    public const MAX_DATA_KEYS = 2000;

    /** @var array<string, DataKey> */
    private array $dataKeys = [];

    /** @var array<string, PurposeKey|null> */
    private array $purposeKeys = [];

    public function __construct(private readonly Keyd $keyd) {}

    public function newDataKey(Domain $domain, string $ref): DataKey
    {
        $key = $this->keyd->newDataKey($domain->value, $ref);
        $this->remember($key);

        return $key;
    }

    public function dataKey(WrappedKey $wrapped): ?DataKey
    {
        return $this->dataKeys($wrapped)[0];
    }

    /** @return list<DataKey|null> */
    public function dataKeys(WrappedKey ...$wrapped): array
    {
        $missing = [];
        foreach ($wrapped as $key) {
            if (! isset($this->dataKeys[$key->cacheKey()])) {
                $missing[$key->cacheKey()] = $key;
            }
        }
        if ($missing !== []) {
            foreach ($this->keyd->unwrap(array_values($missing)) as $unwrapped) {
                if ($unwrapped !== null) {
                    $this->remember($unwrapped);
                }
            }
        }
        $out = [];
        foreach ($wrapped as $key) {
            $out[] = $this->dataKeys[$key->cacheKey()] ?? null;
        }

        return $out;
    }

    public function purposeKey(Purpose $purpose, int $version = 0): ?PurposeKey
    {
        $index = $purpose->value.':'.$version;
        if (! array_key_exists($index, $this->purposeKeys)) {
            $key = $this->keyd->purposeKey($purpose, $version);
            if ($key !== null && $key->notAfter !== 0 && $key->notAfter <= CarbonImmutable::now()->getTimestamp()) {
                $key = null;
            }
            $this->purposeKeys[$index] = $key;
        }

        return $this->purposeKeys[$index];
    }

    public function requirePurposeKey(Purpose $purpose, int $version = 0): PurposeKey
    {
        return $this->purposeKey($purpose, $version) ?? throw KeydUnavailable::of('failed');
    }

    public function currentEpoch(Purpose $purpose): int
    {
        return $purpose->epochAt(CarbonImmutable::now()->getTimestamp());
    }

    public function forget(): void
    {
        $this->dataKeys = [];
        $this->purposeKeys = [];
    }

    private function remember(DataKey $key): void
    {
        if (count($this->dataKeys) >= self::MAX_DATA_KEYS) {
            array_shift($this->dataKeys);
        }
        $this->dataKeys[$key->wrapped->cacheKey()] = $key;
    }
}

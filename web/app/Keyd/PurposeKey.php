<?php

declare(strict_types=1);

namespace App\Keyd;

use SensitiveParameter;

final class PurposeKey
{
    private ?string $key;

    public function __construct(
        public readonly Purpose $purpose,
        public readonly int $version,
        #[SensitiveParameter] string $key,
        public readonly int $notAfter,
    ) {
        if (mb_strlen($key, '8bit') !== 32 || $key === str_repeat("\0", 32) || $version < 0 || $notAfter < 0) {
            throw KeydUnavailable::malformed();
        }
        $this->key = $key;
    }

    public function bytes(): string
    {
        return $this->key ?? throw new KeyNotSerializable;
    }

    public function derive(string $label): string
    {
        return hash_hkdf('sha256', $this->bytes(), 32, 'doxland-'.$this->purpose->label().'-v1 '.$label."\0");
    }

    public function __destruct()
    {
        if ($this->key !== null) {
            sodium_memzero($this->key);
        }
    }

    /** @return array<string, string|int> */
    public function __debugInfo(): array
    {
        return ['purpose' => $this->purpose->label(), 'version' => $this->version, 'key' => '<redacted>'];
    }

    public function __serialize(): array
    {
        throw new KeyNotSerializable;
    }
}

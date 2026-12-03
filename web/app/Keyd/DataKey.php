<?php

declare(strict_types=1);

namespace App\Keyd;

use SensitiveParameter;

final class DataKey
{
    private ?string $key;

    public function __construct(
        #[SensitiveParameter] string $key,
        public readonly WrappedKey $wrapped,
    ) {
        if (mb_strlen($key, '8bit') !== 32 || $key === str_repeat("\0", 32)) {
            throw KeydUnavailable::malformed();
        }
        $this->key = $key;
    }

    public function bytes(): string
    {
        return $this->key ?? throw new KeyNotSerializable;
    }

    public function __destruct()
    {
        if ($this->key !== null) {
            sodium_memzero($this->key);
        }
    }

    /** @return array<string, string> */
    public function __debugInfo(): array
    {
        return ['key' => '<redacted>', 'ref' => $this->wrapped->ref];
    }

    public function __serialize(): array
    {
        throw new KeyNotSerializable;
    }
}

<?php

declare(strict_types=1);

namespace App\Seal;

use App\Keyd\DataKey;
use App\Keyd\Domain;
use LogicException;
use SensitiveParameter;

final readonly class Seals
{
    public function __construct(private ObjectKeys $keys) {}

    public function seal(Purpose $purpose, string $ref, string $row, int $version, #[SensitiveParameter] string $data): string
    {
        return Sealer::seal($purpose, $this->keys->findOrCreate(self::domain($purpose), $ref)->bytes(), $row, $version, $data);
    }

    public function open(Purpose $purpose, string $ref, string $row, int $version, string $sealed): string
    {
        $key = $this->keys->find(self::domain($purpose), $ref) ?? throw SealFailure::missingKey();

        return Sealer::open($purpose, $key->bytes(), $row, $version, $sealed);
    }

    public function openWith(Purpose $purpose, ?DataKey $key, string $row, int $version, string $sealed): string
    {
        if ($key === null) {
            throw SealFailure::missingKey();
        }

        return Sealer::open($purpose, $key->bytes(), $row, $version, $sealed);
    }

    public function tryOpen(Purpose $purpose, string $ref, string $row, int $version, mixed $sealed): ?string
    {
        $bytes = ObjectKeys::bytes($sealed);
        if ($bytes === null) {
            return null;
        }
        try {
            return $this->open($purpose, $ref, $row, $version, $bytes);
        } catch (SealFailure) {
            return null;
        }
    }

    public function shred(Domain $domain, string $ref): bool
    {
        return $this->keys->delete($domain, $ref);
    }

    public function keys(): ObjectKeys
    {
        return $this->keys;
    }

    private static function domain(Purpose $purpose): Domain
    {
        return $purpose->domain() ?? throw new LogicException('An epoch purpose has no object key.');
    }
}

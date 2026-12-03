<?php

declare(strict_types=1);

namespace App\Auth\WebAuthn;

use Carbon\CarbonImmutable;

final readonly class Passkey
{
    public const TRANSPORTS = ['usb', 'nfc', 'ble', 'internal', 'hybrid', 'smart-card'];

    public const MAX_PER_USER = 10;

    public const NAME_MAX = 64;

    /** @param list<string> $transports */
    public function __construct(
        public string $id,
        public string $userId,
        public string $credentialId,
        public string $publicKey,
        public int $algorithm,
        public int $signCount,
        public bool $backupEligible,
        public bool $backedUp,
        public bool $discoverable,
        public bool $passwordless,
        public array $transports,
        public string $name,
        public CarbonImmutable $createdAt,
        public ?CarbonImmutable $lastUsedAt,
        public ?CarbonImmutable $suspendedAt,
    ) {}

    public function suspended(): bool
    {
        return $this->suspendedAt !== null;
    }

    /** @return array{type: 'public-key', id: string, transports?: list<string>} */
    public function descriptor(): array
    {
        $descriptor = ['type' => 'public-key', 'id' => Base64Url::encode($this->credentialId)];
        if ($this->transports !== []) {
            $descriptor['transports'] = $this->transports;
        }

        return $descriptor;
    }

    /** @return array{id: string, user_id: string, name: string} */
    public function __debugInfo(): array
    {
        return ['id' => $this->id, 'user_id' => $this->userId, 'name' => $this->name];
    }
}

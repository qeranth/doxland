<?php

declare(strict_types=1);

namespace App\Auth\WebAuthn;

final readonly class Registration
{
    /** @param list<string> $transports */
    public function __construct(
        public string $credentialId,
        public string $publicKey,
        public int $algorithm,
        public int $signCount,
        public bool $backupEligible,
        public bool $backupState,
        public bool $discoverable,
        public array $transports,
    ) {}

    /** @return array{algorithm: int, discoverable: bool} */
    public function __debugInfo(): array
    {
        return ['algorithm' => $this->algorithm, 'discoverable' => $this->discoverable];
    }
}

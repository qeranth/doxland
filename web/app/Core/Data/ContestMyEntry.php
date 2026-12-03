<?php

declare(strict_types=1);

namespace App\Core\Data;

final readonly class ContestMyEntry
{
    /** @param value-of<SocialCodes::ENTRY_STATES> $state */
    public function __construct(
        public string $pasteId,
        public string $state,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        return new self(Json::string($data, 'paste_id', Json::PASTE_ID), Json::enum($data, 'state', SocialCodes::ENTRY_STATES));
    }
}

<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;

final readonly class ForkSource
{
    public function __construct(
        public ?string $pasteId,
        public ?int $revision,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        $pasteId = Json::nullableString($data, 'paste_id', Json::PASTE_ID);
        $revision = $data['revision'] ?? null;
        if (! array_key_exists('revision', $data) || ($revision !== null && ! is_int($revision))) {
            throw CoreUnavailable::malformed('revision');
        }
        $revision = $revision === null ? null : Json::int($data, 'revision', 1, PasteMeta::MAX_REVISION);
        if (($pasteId === null) !== ($revision === null)) {
            throw CoreUnavailable::malformed('forked_from');
        }

        return new self($pasteId, $revision);
    }

    public function available(): bool
    {
        return $this->pasteId !== null && $this->revision !== null;
    }
}

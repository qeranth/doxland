<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;

final readonly class NotificationPaste
{
    public function __construct(
        public string $id,
        public ?string $title,
        public bool $protected,
        public ?string $vaultEntry = null,
        public ?string $e2eRoot = null,
        public int $vaultVersion = 0,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        $protected = Json::bool($data, 'protected');
        $title = Json::nullableString($data, 'title', null, 120);
        if ($protected && $title !== null) {
            throw CoreUnavailable::malformed('paste');
        }
        $vaultEntry = array_key_exists('vault_entry', $data) ? Json::nullableString($data, 'vault_entry', Viewer::VAULT_ENTRY) : null;
        $e2eRoot = array_key_exists('e2e_root', $data) ? Json::nullableString($data, 'e2e_root', E2eRef::ENVELOPE_ID) : null;
        $vaultVersion = array_key_exists('vault_version', $data) ? Json::int($data, 'vault_version', 0, Viewer::MAX_VERSION) : ($vaultEntry === null ? 0 : 1);
        if ((($vaultEntry !== null || $e2eRoot !== null) && (! $protected || $e2eRoot === null)) || (($vaultEntry === null) !== ($vaultVersion === 0))) {
            throw CoreUnavailable::malformed('vault_entry');
        }

        return new self(Json::string($data, 'id', Json::PASTE_ID), $title, $protected, $vaultEntry, $e2eRoot, $vaultVersion);
    }

    /** @return array{paste: string, root: string, entry: string|null, version: int}|null */
    public function vault(): ?array
    {
        return $this->e2eRoot === null ? null : ['paste' => $this->id, 'root' => $this->e2eRoot, 'entry' => $this->vaultEntry, 'version' => $this->vaultVersion];
    }
}

<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;

final readonly class CrewViewer
{
    /** @param 'owner'|'admin'|'member'|null $role */
    public function __construct(
        public ?string $role,
        public bool $invited,
        public bool $requested,
        public bool $canAsk,
        public int $keyEpoch,
        public bool $rotationDue,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        Json::exact($data, ['role', 'invited', 'requested', 'can_ask', 'key_epoch', 'rotation_due', 'has_key', 'has_grant'], 'crew_viewer');
        $role = Json::nullableEnum($data, 'role', Crew::ROLES);
        $invited = Json::bool($data, 'invited');
        $requested = Json::bool($data, 'requested');
        $canAsk = Json::bool($data, 'can_ask');
        $epoch = $data['key_epoch'] === null ? null : Json::int($data, 'key_epoch', 0, 2_147_483_647);
        $due = $data['rotation_due'] === null ? null : Json::bool($data, 'rotation_due');
        $hasKey = Json::bool($data, 'has_key');
        $hasGrant = Json::bool($data, 'has_grant');
        if (($role !== null && ($invited || $requested || $canAsk)) || ($role === null) !== ($epoch === null) || ($epoch === null) !== ($due === null)
            || ($role === null && ($hasKey || $hasGrant))) {
            throw CoreUnavailable::malformed('crew_viewer');
        }

        return new self($role, $invited, $requested, $canAsk, $epoch ?? 0, $due ?? false);
    }

    public function isMember(): bool
    {
        return $this->role !== null;
    }

    public function isAdmin(): bool
    {
        return $this->role === 'owner' || $this->role === 'admin';
    }

    /** @return array{role: 'owner'|'admin'|'member'|null, invited: bool, requested: bool, can_ask: bool, epoch: int, rotation_due: bool} */
    public function view(): array
    {
        return ['role' => $this->role, 'invited' => $this->invited, 'requested' => $this->requested, 'can_ask' => $this->canAsk, 'epoch' => $this->keyEpoch, 'rotation_due' => $this->rotationDue];
    }
}

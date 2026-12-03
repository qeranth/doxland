<?php

declare(strict_types=1);

namespace App\Auth;

use JsonException;

final readonly class AuditRecord
{
    /** @param array<array-key, mixed> $details */
    public function __construct(
        public int $seq,
        public string $at,
        public string $actorId,
        public string $actorUsername,
        public string $action,
        public string $targetType,
        public string $targetId,
        public array $details,
        public string $ipHash,
        public string $prevHash,
        public string $hash,
        public ?string $sealed = null,
    ) {}

    public static function fromRow(object $row): ?self
    {
        $seq = $row->seq ?? null;
        $sealed = $row->details_sealed ?? null;
        if ($sealed !== null && (! is_string($sealed) || preg_match('/\A[A-Za-z0-9_-]{100,}\z/', $sealed) !== 1)) {
            return null;
        }
        $strings = [];
        foreach (['at', 'actor_id', 'actor_username', 'action', 'target_type', 'target_id', 'details', 'ip_hash', 'prev_hash', 'hash'] as $field) {
            $value = $row->{$field} ?? null;
            if (! is_string($value)) {
                return null;
            }
            $strings[$field] = $value;
        }
        if (! is_int($seq)) {
            return null;
        }
        try {
            $details = json_decode($strings['details'], true, 32, JSON_THROW_ON_ERROR);
        } catch (JsonException) {
            return null;
        }
        if (! is_array($details) || ($sealed !== null && $details !== [])) {
            return null;
        }

        return new self(
            $seq,
            $strings['at'],
            $strings['actor_id'],
            $strings['actor_username'],
            $strings['action'],
            $strings['target_type'],
            $strings['target_id'],
            $details,
            $strings['ip_hash'],
            $strings['prev_hash'],
            $strings['hash'],
            $sealed,
        );
    }

    /** @param array<array-key, mixed> $details */
    public function withDetails(array $details): self
    {
        return new self(
            $this->seq,
            $this->at,
            $this->actorId,
            $this->actorUsername,
            $this->action,
            $this->targetType,
            $this->targetId,
            $details,
            $this->ipHash,
            $this->prevHash,
            $this->hash,
            $this->sealed,
        );
    }

    public function withStored(int $seq, string $hash): self
    {
        return new self(
            $seq,
            $this->at,
            $this->actorId,
            $this->actorUsername,
            $this->action,
            $this->targetType,
            $this->targetId,
            $this->details,
            $this->ipHash,
            $this->prevHash,
            $hash,
            $this->sealed,
        );
    }

    public function withSealed(string $sealed): self
    {
        return new self(
            $this->seq,
            $this->at,
            $this->actorId,
            $this->actorUsername,
            $this->action,
            $this->targetType,
            $this->targetId,
            $this->details,
            $this->ipHash,
            $this->prevHash,
            $this->hash,
            $sealed,
        );
    }

    public function detailsText(): string
    {
        $parts = [];
        foreach ($this->details as $key => $value) {
            $parts[] = $key.'='.(is_scalar($value) || $value === null ? var_export($value, true) : json_encode($value, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE));
        }

        return implode(' ', $parts);
    }
}

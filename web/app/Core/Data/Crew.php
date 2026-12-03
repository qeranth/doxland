<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;
use Carbon\CarbonImmutable;

final readonly class Crew
{
    public const POLICIES = ['anyone', 'invite'];

    public const STATES = ['active', 'hidden'];

    public const TEXT_STATES = ['checking', 'clear', 'held'];

    public const ROLES = ['owner', 'admin', 'member'];

    public const MAX_MEMBERS = 100;

    public const NAME_MAX = 40;

    public const DESCRIPTION_MAX = 500;

    /**
     * @param  'anyone'|'invite'  $joinPolicy
     * @param  'active'|'hidden'  $state
     * @param  'checking'|'clear'|'held'  $textState
     */
    public function __construct(
        public string $id,
        public string $tag,
        public ?string $name,
        public ?string $description,
        public int $members,
        public CarbonImmutable $createdAt,
        public string $joinPolicy,
        public string $state,
        public string $textState,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        Json::exact($data, ['crew_id', 'tag', 'name', 'description', 'members', 'created_at', 'join_policy', 'state', 'text_state'], 'crew');
        $name = Json::nullableString($data, 'name', null, self::NAME_MAX);
        $description = Json::nullableString($data, 'description', null, self::DESCRIPTION_MAX);
        if (($name !== null && (mb_strlen($name) < 3 || preg_match('/[\p{Cc}\p{Cf}]/u', $name) === 1))
            || ($description !== null && preg_match('/[\x{0000}-\x{0009}\x{000B}-\x{001F}\x{007F}\p{Cf}]/u', $description) === 1)
            || ($name === null && $description !== null)) {
            throw CoreUnavailable::malformed('crew');
        }

        return new self(
            Json::string($data, 'crew_id', Json::UUID),
            Json::string($data, 'tag', UserRef::CREW_TAG),
            $name,
            $description,
            Json::int($data, 'members', 1, self::MAX_MEMBERS),
            Json::time($data, 'created_at'),
            Json::enum($data, 'join_policy', self::POLICIES),
            Json::enum($data, 'state', self::STATES),
            Json::enum($data, 'text_state', self::TEXT_STATES),
        );
    }

    /** @return array{tag: string, name: string|null, description: string|null, members: int, created_at: CarbonImmutable, join_policy: 'anyone'|'invite', state: 'active'|'hidden', text_state: 'checking'|'clear'|'held'} */
    public function view(): array
    {
        return [
            'tag' => $this->tag,
            'name' => $this->name,
            'description' => $this->description,
            'members' => $this->members,
            'created_at' => $this->createdAt,
            'join_policy' => $this->joinPolicy,
            'state' => $this->state,
            'text_state' => $this->textState,
        ];
    }
}

<?php

declare(strict_types=1);

namespace App\View;

use Carbon\CarbonImmutable;
use Throwable;

final readonly class Groups
{
    public const GID = '/\A[A-Za-z0-9_-]{22}\z/';

    public const ROLES = ['owner', 'admin', 'member'];

    public const MEMBERS_MAX = 100;

    public const PICKER_MAX = 99;

    public const REPORT_REASONS = ['harassment', 'spam', 'illegal', 'targeting', 'other'];

    public const WORDS = ['untitled', 'records_failed', 'waiting_keys', 'renamed', 'topic_changed', 'avatar_changed', 'added', 'joined', 'left', 'removed', 'role', 'succeeded', 'deleted', 'removed_by_staff', 'key_changed', 'blocked_message', 'show', 'invited_by', 'history_note', 'leave_confirm', 'remove_confirm', 'transfer_confirm', 'delete_confirm', 'never_again', 'add', 'added_state', 'invite', 'invited_state', 'join', 'joined_state', 'cannot_add', 'full', 'too_many', 'suspended'];

    private function __construct(
        public string $gid,
        public string $family,
        public ?string $crewTag,
        public string $role,
        public bool $invited,
        public int $members,
        public int $epoch,
        public int $stateVersion,
        public bool $unread,
        public bool $muted,
        public bool $rotationDue,
        public ?CarbonImmutable $activity,
    ) {}

    public static function from(mixed $group): ?self
    {
        $gid = data_get($group, 'gid');
        $family = data_get($group, 'family');
        if (! is_string($gid) || preg_match(self::GID, $gid) !== 1 || ! in_array($family, ['group', 'crew'], true)) {
            return null;
        }
        $tag = data_get($group, 'crew_tag');
        $tag = is_string($tag) && preg_match(NameRef::CREW_TAG, $tag) === 1 ? $tag : null;
        if (($family === 'crew') !== ($tag !== null)) {
            return null;
        }
        $role = data_get($group, 'role');

        return new self(
            gid: $gid,
            family: $family,
            crewTag: $tag,
            role: is_string($role) && in_array($role, self::ROLES, true) ? $role : 'member',
            invited: data_get($group, 'state') === 'invited',
            members: self::count(data_get($group, 'members'), self::MEMBERS_MAX),
            epoch: self::count(data_get($group, 'epoch'), PHP_INT_MAX),
            stateVersion: self::count(data_get($group, 'state_version'), PHP_INT_MAX),
            unread: data_get($group, 'unread') === true,
            muted: data_get($group, 'muted') === true,
            rotationDue: data_get($group, 'rotation_due') === true,
            activity: self::time(data_get($group, 'activity_minute')),
        );
    }

    /** @return list<self> */
    public static function list(mixed $groups): array
    {
        return array_values(array_filter(array_map(self::from(...), Rows::items($groups)), static fn (?self $group): bool => $group !== null));
    }

    public function manager(): bool
    {
        return $this->role === 'owner' || $this->role === 'admin';
    }

    public function url(string $path = ''): string
    {
        return $this->family === 'crew' && $this->crewTag !== null ? url('/crew/'.$this->crewTag.'/chat') : url('/groups/'.$this->gid.$path);
    }

    public function label(): ?string
    {
        return $this->crewTag === null ? null : '<'.mb_strtoupper($this->crewTag).'>';
    }

    /** @return array<string, string> */
    public static function words(): array
    {
        $words = [];
        foreach (self::WORDS as $key) {
            $words[$key] = Text::get('community.groups.'.$key);
        }

        return $words;
    }

    private static function count(mixed $value, int $max): int
    {
        return is_int($value) && $value >= 0 ? min($value, $max) : 0;
    }

    private static function time(mixed $value): ?CarbonImmutable
    {
        if ($value instanceof CarbonImmutable) {
            return $value;
        }
        if (! is_string($value) || preg_match('/\A[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}Z\z/', $value) !== 1) {
            return null;
        }
        try {
            return CarbonImmutable::createFromFormat('Y-m-d\TH:i:s\Z', $value, 'UTC') ?: null;
        } catch (Throwable) {
            return null;
        }
    }
}

<?php

declare(strict_types=1);

namespace App\View;

use Carbon\CarbonImmutable;

final readonly class Crews
{
    public const ROLES = ['owner', 'admin', 'member'];

    public const NAME_MAX = 40;

    public const DESCRIPTION_MAX = 500;

    public const MEMBERS_MAX = 100;

    private function __construct(
        public string $id,
        private string $code,
        private ?string $title,
        private string $text,
        public int $members,
        public ?CarbonImmutable $since,
        public string $policy,
        public string $state,
        private bool $held,
    ) {}

    public static function from(mixed $crew): ?self
    {
        $tag = data_get($crew, 'tag');
        if (! is_string($tag) || preg_match(NameRef::CREW_TAG, $tag) !== 1) {
            return null;
        }
        $id = data_get($crew, 'id');
        $name = data_get($crew, 'name');
        $description = data_get($crew, 'description');
        $members = data_get($crew, 'members');
        $since = data_get($crew, 'created_at') ?? data_get($crew, 'createdAt');

        return new self(
            id: is_string($id) && preg_match('/\A[0-9a-f-]{36}\z/', $id) === 1 ? $id : '',
            code: $tag,
            title: is_string($name) && $name !== '' ? mb_substr($name, 0, self::NAME_MAX) : null,
            text: is_string($description) ? mb_substr($description, 0, self::DESCRIPTION_MAX) : '',
            members: is_int($members) && $members >= 0 ? min($members, self::MEMBERS_MAX) : 0,
            since: $since instanceof CarbonImmutable ? $since : null,
            policy: (data_get($crew, 'join_policy') ?? data_get($crew, 'joinPolicy')) === 'invite' ? 'invite' : 'anyone',
            state: data_get($crew, 'state') === 'hidden' ? 'hidden' : 'active',
            held: (data_get($crew, 'text_state') ?? data_get($crew, 'textState')) !== 'clear',
        );
    }

    public static function role(mixed $viewer): ?string
    {
        $role = data_get($viewer, 'role');

        return is_string($role) && in_array($role, self::ROLES, true) ? $role : null;
    }

    public static function flag(mixed $viewer, string $flag): bool
    {
        return data_get($viewer, $flag) === true;
    }

    public function tag(): string
    {
        return $this->code;
    }

    public function name(): ?string
    {
        return $this->title;
    }

    public function description(): string
    {
        return $this->text;
    }

    public function checking(): bool
    {
        return $this->held;
    }

    public function label(): string
    {
        return '<'.mb_strtoupper($this->code).'>';
    }

    public function url(string $path = ''): string
    {
        return url('/crew/'.$this->code.$path);
    }
}

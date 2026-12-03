<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;
use App\View\NameStyles;

final readonly class UserRef
{
    public const ROLES = ['user', 'moderator', 'admin'];

    public const CREW_TAG = '/\A[a-z][a-z0-9]{1,4}\z/';

    /**
     * @param  'rich'|'elite'|null  $rank
     * @param  'user'|'moderator'|'admin'  $role
     * @param  array{colour: string|null, effect: string}|null  $style
     * @param  array{tag: string}|null  $crew
     */
    public function __construct(
        public string $username,
        public ?string $rank,
        public string $role,
        public ?array $style,
        public ?array $crew,
    ) {}

    /** @param 'rich'|'elite'|null $rank */
    public static function plain(string $username, ?string $rank): self
    {
        if (preg_match(Json::USERNAME, $username) !== 1) {
            throw CoreUnavailable::malformed('username');
        }

        return new self($username, $rank, 'user', null, null);
    }

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        Json::exact($data, ['username', 'rank', 'role', 'style', 'crew'], 'user_ref');
        $rank = Rank::optional($data, 'rank');
        $role = Json::enum($data, 'role', self::ROLES);
        $style = null;
        if ($data['style'] !== null) {
            $raw = Json::object($data, 'style');
            Json::exact($raw, ['colour', 'effect'], 'style');
            $colour = Json::nullableEnum($raw, 'colour', [...NameStyles::COLOURS, ...array_keys(NameStyles::TWO_TONES)]);
            $effect = Json::enum($raw, 'effect', NameStyles::EFFECTS);
            if ($role === 'user' && NameStyles::allowed($rank, $colour, $effect) && ($colour !== null || $effect !== 'none')) {
                $style = ['colour' => $colour, 'effect' => $effect];
            }
        }
        $crew = null;
        if ($data['crew'] !== null) {
            $raw = Json::object($data, 'crew');
            Json::exact($raw, ['tag'], 'crew');
            $crew = ['tag' => Json::string($raw, 'tag', self::CREW_TAG)];
        }

        return new self(Json::string($data, 'username', Json::USERNAME), $rank, $role, $style, $crew);
    }

    /**
     * @param  array<array-key, mixed>  $data
     * @param  'rich'|'elite'|null  $rank
     */
    public static function member(array $data, string $key, ?string $username, ?string $rank): ?self
    {
        if (! array_key_exists($key, $data)) {
            return $username === null ? null : self::plain($username, $rank);
        }
        if ($data[$key] === null) {
            return $username === null ? null : self::plain($username, $rank);
        }
        $ref = self::fromArray(Json::object($data, $key));
        if ($ref->username !== $username) {
            throw CoreUnavailable::malformed($key);
        }

        return $ref;
    }

    public function isStaff(): bool
    {
        return $this->role !== 'user';
    }

    public function crewTag(): ?string
    {
        return $this->crew['tag'] ?? null;
    }

    /** @return array{username: string, rank: 'rich'|'elite'|null, role: 'user'|'moderator'|'admin', style: array{colour: string|null, effect: string}|null, crew: array{tag: string}|null} */
    public function toArray(): array
    {
        return ['username' => $this->username, 'rank' => $this->rank, 'role' => $this->role, 'style' => $this->style, 'crew' => $this->crew];
    }
}

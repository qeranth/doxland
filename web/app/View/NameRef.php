<?php

declare(strict_types=1);

namespace App\View;

use Illuminate\Support\HtmlString;

final readonly class NameRef
{
    public const USERNAME = '/\A[a-z0-9_]{3,24}\z/';

    public const CREW_TAG = '/\A[a-z][a-z0-9]{1,4}\z/';

    public const ROLES = ['user', 'moderator', 'admin'];

    /**
     * @param  'rich'|'elite'|null  $rank
     * @param  'user'|'moderator'|'admin'  $role
     */
    public function __construct(
        public string $username,
        public ?string $rank = null,
        public string $role = 'user',
        public ?string $colour = null,
        public ?string $effect = null,
        public ?string $crew = null,
    ) {}

    public static function from(mixed $user, mixed $name = null, mixed $rank = null): ?self
    {
        if ($user instanceof self) {
            return $user;
        }
        if ($user === null || is_string($user)) {
            $username = $user ?? $name;

            return is_string($username) && preg_match(self::USERNAME, $username) === 1 ? new self($username, self::rank($rank)) : null;
        }
        $fields = self::fields($user);
        $username = $fields['username'] ?? null;
        if (! is_string($username) || preg_match(self::USERNAME, $username) !== 1) {
            $username = $name;
        }
        if (! is_string($username) || preg_match(self::USERNAME, $username) !== 1) {
            return null;
        }
        $known = self::rank(array_key_exists('rank', $fields) ? $fields['rank'] : $rank);
        $role = $fields['role'] ?? 'user';
        $role = is_string($role) && in_array($role, self::ROLES, true) ? $role : 'user';
        $style = self::fields($fields['style'] ?? null);
        $colour = $style['colour'] ?? null;
        $effect = $style['effect'] ?? 'none';
        $styled = $role === 'user' && (is_string($colour) || $colour === null) && is_string($effect)
            && NameStyles::allowed($known, $colour, $effect);
        $tag = self::fields($fields['crew'] ?? null)['tag'] ?? null;

        return new self(
            username: $username,
            rank: $known,
            role: $role,
            colour: $styled && is_string($colour) ? $colour : null,
            effect: $styled && is_string($effect) && $effect !== 'none' ? $effect : null,
            crew: is_string($tag) && preg_match(self::CREW_TAG, $tag) === 1 ? $tag : null,
        );
    }

    /** @return 'rich'|'elite'|null */
    public static function rank(mixed $rank): ?string
    {
        return match ($rank) {
            'rich' => 'rich',
            'elite' => 'elite',
            default => null,
        };
    }

    public function staff(): bool
    {
        return $this->role !== 'user';
    }

    public function animated(): bool
    {
        return $this->effect !== null && NameStyles::animated($this->effect);
    }

    public static function rowClass(?self $ref): HtmlString
    {
        $classes = $ref?->rowClasses() ?? [];

        return new HtmlString($classes === [] ? '' : ' class="'.e(implode(' ', $classes)).'"');
    }

    /** @return list<string> */
    public function rowClasses(): array
    {
        if ($this->staff() || $this->rank === null) {
            return [];
        }

        return array_values(array_filter(['nm-row', 'nm-row-'.$this->rank, $this->colourClass()]));
    }

    public function colourClass(): ?string
    {
        if ($this->colour === null) {
            return null;
        }

        return NameStyles::twoTone($this->colour) ? 'nm-g-'.$this->colour : 'nm-c-'.$this->colour;
    }

    /** @return array<string, mixed> */
    private static function fields(mixed $value): array
    {
        $fields = is_object($value) ? get_object_vars($value) : (is_array($value) ? $value : []);
        $out = [];
        foreach ($fields as $key => $field) {
            if (is_string($key)) {
                $out[$key] = $field;
            }
        }

        return $out;
    }
}

<?php

declare(strict_types=1);

namespace App\View;

use App\Support\Nav\Nav;
use Illuminate\Http\Request;

final readonly class Shell
{
    public const NEW_CURRENT_ROUTES = ['paste.new', 'paste.store'];

    public const MAX_UNREAD = 99_999;

    public const USER_ID = '/\A[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\z/';

    /**
     * @param  'full'|'compact'  $head
     * @param  'new'|'browse'|'search'|null  $section
     * @param  'login'|'inbox'|'me'|null  $account
     * @param  'guest'|'user'|'moderator'|'admin'  $role
     * @param  'rich'|'elite'|null  $rank
     */
    public function __construct(
        public bool $nav,
        public string $head,
        public ?string $section,
        public ?string $account,
        public string $session,
        public ?string $marker,
        public ?string $user,
        public string $role,
        public ?string $rank,
        public int $unread,
        public ?string $crew,
        public string $theme,
        public ?string $assets,
    ) {}

    /**
     * @param  array{rank: ?string, role: string, crew: ?string}|null  $me
     */
    public static function of(Request $request, bool $compact, ?string $route, ?array $me, int $unread, string $theme, ?string $user = null): self
    {
        $marker = $me === null ? null : Nav::marker($request);
        $assets = Nav::assets();

        return new self(
            nav: Nav::enabled() && ! self::outside($route),
            head: $compact ? 'compact' : 'full',
            section: Nav::section($route),
            account: Nav::account($route),
            session: $marker === null ? Nav::GUEST : Nav::digest($marker),
            marker: $marker,
            user: $marker !== null && is_string($user) && preg_match(self::USER_ID, $user) === 1 ? $user : null,
            role: $me === null ? 'guest' : (in_array($me['role'], ['moderator', 'admin'], true) ? $me['role'] : 'user'),
            rank: $me !== null && in_array($me['rank'], ['rich', 'elite'], true) ? $me['rank'] : null,
            unread: max(0, min(self::MAX_UNREAD, $unread)),
            crew: $me !== null && is_string($me['crew']) && preg_match(NameRef::CREW_TAG, $me['crew']) === 1 ? $me['crew'] : null,
            theme: $theme,
            assets: $assets,
        );
    }

    public static function outside(?string $route): bool
    {
        return is_string($route) && ($route === 'admin' || str_starts_with($route, 'admin.'));
    }

    /** @return 'new'|'browse'|'search' */
    public function box(): string
    {
        return $this->section ?? 'new';
    }

    public function current(string $item, ?string $route): bool
    {
        return match ($item) {
            'new' => in_array($route, self::NEW_CURRENT_ROUTES, true),
            'browse', 'search' => $this->section === $item,
            default => false,
        };
    }

    /**
     * @return array{head: string, section: ?string, account: ?string, session: string, role: string, rank: ?string, unread: int, crew: ?string, theme: string, assets: ?string}
     */
    public function envelope(): array
    {
        return [
            'head' => $this->head,
            'section' => $this->section,
            'account' => $this->account,
            'session' => $this->session,
            'role' => $this->role,
            'rank' => $this->rank,
            'unread' => $this->unread,
            'crew' => $this->crew,
            'theme' => $this->theme,
            'assets' => $this->assets,
        ];
    }
}

<?php

declare(strict_types=1);

namespace App\View\Composers;

use App\Core\Actor;
use App\Core\CrewsApi;
use App\Core\GroupsApi;
use App\Core\MessagesApi;
use App\Core\MisconfiguredService;
use App\Core\Ranks;
use App\Core\SiteStats;
use App\Core\SocialApi;
use App\Models\User;
use App\Support\I18n\ClientCatalog;
use App\Support\I18n\Locale;
use App\Support\I18n\Locales;
use App\Support\Nav\Nav;
use App\Support\Onion;
use App\View\JsonScript;
use App\View\NameRef;
use App\View\Prefs;
use App\View\Shell;
use Carbon\CarbonImmutable;
use Illuminate\Contracts\Foundation\Application;
use Illuminate\Http\Request;
use Illuminate\Routing\Route;
use Illuminate\Support\Facades\Log;
use Illuminate\Support\HtmlString;
use Illuminate\View\View;
use Throwable;

final class SiteComposer
{
    public const EMPTY_CATALOG = '{"locale":"en","plurals":["one","other"],"messages":{}}';

    public const CHANNEL = '/\A[A-Za-z][A-Za-z0-9_]{4,31}\z/';

    public const FULL_HEADER_ROUTES = ['home'];

    public const MAX_UNREAD = 1_000_000;

    public function __construct(
        private readonly Application $app,
        private readonly Request $request,
        private readonly SiteStats $stats,
        private readonly Locales $locales,
        private readonly ClientCatalog $client,
        private readonly Ranks $ranks,
        private readonly SocialApi $social,
        private readonly MessagesApi $messages,
        private readonly CrewsApi $crews,
        private readonly GroupsApi $groups,
    ) {}

    public function compose(View $view): void
    {
        $route = $this->request->route();
        $routeName = $route instanceof Route ? $route->getName() : null;
        $locale = $this->locales->get($this->app->getLocale());
        $user = $this->user();
        $actor = $this->actor();
        $rank = $user !== null && $actor !== null ? $this->rank($actor) : null;
        $signedIn = $user !== null && $actor !== null && $this->request->hasSession();
        $data = $view->getData();
        $me = $user === null ? null : [
            'username' => $user->username,
            'rank' => $rank,
            'joined' => $user->created_at instanceof CarbonImmutable ? $user->created_at->utc()->format('Y-m-d') : null,
            'staff' => $user->isStaff(),
            'role' => in_array($user->role, ['moderator', 'admin'], true) ? $user->role : 'user',
            'crew' => $signedIn && $actor !== null ? $this->crew($actor) : null,
        ];
        $prefs = Prefs::of($this->request, $user, $rank);
        $inbox = $user !== null && $actor !== null ? $this->unread($actor) : null;
        $messages = $signedIn && $actor !== null ? $this->messagesUnread($actor) : null;
        $groups = $signedIn && $actor !== null ? $this->groupsUnread($actor) : null;
        $compact = is_bool($data['compactHeader'] ?? null) ? $data['compactHeader'] : ! in_array($routeName, self::FULL_HEADER_ROUTES, true);
        $shell = Shell::of($this->request, $compact, $routeName, $me, ($inbox ?? 0) + ($messages ?? 0) + ($groups ?? 0), $prefs['theme'], $user?->id);
        $fragment = $shell->nav && Nav::fragment($this->request);

        $view->with([
            'siteUser' => $user,
            'siteRoute' => $routeName,
            'siteLocale' => $locale->code,
            'siteLang' => $locale->lang,
            'siteDir' => $locale->dir,
            'siteLocaleName' => $locale->native,
            'siteChannel' => self::channel(config('doxland.tg.channel_username')),
            'siteOnion' => self::onion(),
            'siteForms' => Prefs::forms($this->request),
            'siteMessages' => config('doxland.messages') !== 'off',
            'me' => $me,
            'prefs' => $prefs,
            'inboxUnread' => $inbox,
            'messagesUnread' => $messages,
            'groupsUnread' => $groups,
            'compactHeader' => $compact,
            'shell' => $shell,
            'navFragment' => $fragment,
            'pageClass' => Nav::pageClass($this->request),
        ]);
        if (! $fragment) {
            $view->with([
                'siteStats' => $actor === null ? null : $this->stats($actor),
                'siteClient' => $this->island($locale),
            ]);
        }
    }

    public static function channel(mixed $username): ?string
    {
        return is_string($username) && preg_match(self::CHANNEL, $username) === 1 ? $username : null;
    }

    private static function onion(): ?string
    {
        try {
            return Onion::host();
        } catch (MisconfiguredService) {
            return null;
        }
    }

    private function user(): ?User
    {
        if (! $this->request->hasSession()) {
            return null;
        }
        try {
            $candidate = $this->request->user();
        } catch (Throwable $exception) {
            Log::warning('site user unavailable', ['event' => 'view_user_unavailable', 'error_kind' => $exception::class]);

            return null;
        }

        return $candidate instanceof User ? $candidate : null;
    }

    private function actor(): ?Actor
    {
        try {
            return Actor::fromRequest($this->request);
        } catch (Throwable) {
            return null;
        }
    }

    /** @return 'rich'|'elite'|null */
    private function rank(Actor $actor): ?string
    {
        try {
            return $this->ranks->accountLimits($this->request->session(), $actor)->rank;
        } catch (Throwable $exception) {
            Log::warning('site rank unavailable', ['event' => 'view_rank_unavailable', 'error_kind' => $exception::class]);

            return null;
        }
    }

    private function unread(Actor $actor): ?int
    {
        try {
            $unread = $this->social->recentUnread($this->request->session(), $actor);
        } catch (Throwable $exception) {
            Log::warning('inbox count unavailable', ['event' => 'view_inbox_count_unavailable', 'error_kind' => $exception::class]);

            return null;
        }

        return $unread <= self::MAX_UNREAD ? $unread : null;
    }

    private function messagesUnread(Actor $actor): ?int
    {
        $unread = $this->messages->recentUnread($this->request->session(), $actor);

        return $unread !== null && $unread >= 0 && $unread <= self::MAX_UNREAD ? $unread : null;
    }

    private function groupsUnread(Actor $actor): ?int
    {
        $unread = $this->groups->recentUnread($this->request->session(), $actor);

        return $unread !== null && $unread >= 0 && $unread <= self::MAX_UNREAD ? $unread : null;
    }

    private function crew(Actor $actor): ?string
    {
        $tag = $this->crews->myTag($this->request->session(), $actor);

        return $tag !== null && preg_match(NameRef::CREW_TAG, $tag) === 1 ? $tag : null;
    }

    /** @return array{active: int, today: int}|null */
    private function stats(Actor $actor): ?array
    {
        try {
            return $this->stats->footer($actor);
        } catch (Throwable $exception) {
            Log::warning('footer stats unavailable', ['event' => 'view_footer_stats_unavailable', 'error_kind' => $exception::class]);

            return null;
        }
    }

    private function island(Locale $locale): HtmlString
    {
        try {
            return JsonScript::encode($this->client->forLocale($locale->code));
        } catch (Throwable $exception) {
            Log::error('client catalog unavailable', ['event' => 'view_client_catalog_unavailable', 'locale' => $locale->code, 'error_kind' => $exception::class]);

            return new HtmlString(self::EMPTY_CATALOG);
        }
    }
}

<?php

declare(strict_types=1);

namespace App\Http\Controllers\Admin;

use App\Auth\AdminAudit;
use App\Auth\ClientIp;
use App\Auth\CurrentUser;
use App\Auth\FormInput;
use App\Core\Actor;
use App\Core\Admin\Data\ModStats;
use App\Core\Admin\Moderation;
use App\Core\CoreFailure;
use App\Core\CoreUnavailable;
use App\Http\Controllers\Controller;
use App\Models\User;
use App\Support\ValkeyHealth;
use Illuminate\Contracts\Cache\Repository as Cache;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\View\View;
use Throwable;

abstract class AdminController extends Controller
{
    private const COUNTS_KEY = 'admin-nav-counts';

    private const COUNTS_TTL = 15;

    public function __construct(
        protected readonly Moderation $moderation,
        protected readonly AdminAudit $audit,
        private readonly Cache $cache,
        protected readonly ValkeyHealth $valkey,
    ) {}

    /**
     * @param  view-string  $view
     * @param  array<string, mixed>  $data
     */
    protected function page(string $view, array $data, Request $request): View
    {
        return view($view, $data + [
            'adminCounts' => $this->counts($request),
            'isAdmin' => CurrentUser::of($request)->isAdmin(),
        ]);
    }

    protected function actor(Request $request): Actor
    {
        return Actor::fromRequest($request);
    }

    /** @param array<string, string|int|bool|null> $details */
    protected function record(Request $request, string $action, string $targetType, string $targetId, array $details = []): void
    {
        $this->audit->append(CurrentUser::of($request), 'admin.'.$action, $targetType, $targetId, $details, ClientIp::hash($request));
        try {
            $this->cache->forget(self::COUNTS_KEY);
        } catch (Throwable $exception) {
            $this->valkey->failed($exception);
        }
    }

    /**
     * @param  list<string|null>  $ids
     * @return array<string, string>
     */
    protected static function usernames(array $ids): array
    {
        $ids = array_values(array_unique(array_filter($ids, static fn (?string $id): bool => $id !== null && preg_match('/\A[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\z/', $id) === 1)));
        if ($ids === []) {
            return [];
        }
        $names = [];
        foreach (User::query()->whereIn('id', $ids)->get(['id', 'username']) as $user) {
            $names[$user->id] = $user->username;
        }

        return $names;
    }

    protected function reason(Request $request): ?string
    {
        return FormInput::line($request, 'reason', 1, 500);
    }

    protected function note(Request $request): ?string
    {
        return FormInput::line($request, 'note', 0, 500);
    }

    /** @param array<string, string> $parameters */
    protected function fail(string $route, array $parameters, string $message): RedirectResponse
    {
        return redirect()->route($route, $parameters, 303)->withErrors(['action' => $message]);
    }

    /** @param array<string, string> $parameters */
    protected function done(Request $request, string $route, array $parameters, string $message): RedirectResponse
    {
        $request->session()->flash('notice', ['type' => 'ok', 'text' => $message]);

        return redirect()->route($route, $parameters, 303);
    }

    /** @return array{reports: int, flags: int, appeals: int, collections: int}|null */
    private function counts(Request $request): ?array
    {
        try {
            $cached = $this->valkey->available() ? $this->cache->get(self::COUNTS_KEY) : null;
        } catch (Throwable $exception) {
            $this->valkey->failed($exception);
            $cached = null;
        }
        if (is_array($cached) && is_int($cached['reports'] ?? null) && is_int($cached['flags'] ?? null)
            && is_int($cached['appeals'] ?? null) && is_int($cached['collections'] ?? null)) {
            return ['reports' => $cached['reports'], 'flags' => $cached['flags'], 'appeals' => $cached['appeals'], 'collections' => $cached['collections']];
        }
        try {
            $stats = $this->moderation->stats($this->actor($request));
        } catch (CoreUnavailable|CoreFailure) {
            return null;
        }

        return $this->primeCounts($stats);
    }

    /** @return array{reports: int, flags: int, appeals: int, collections: int} */
    protected function primeCounts(ModStats $stats): array
    {
        $counts = ['reports' => $stats->openReports, 'flags' => $stats->openFlags, 'appeals' => $stats->openAppeals ?? 0, 'collections' => $stats->hiddenCollections ?? 0];
        if (! $this->valkey->available()) {
            return $counts;
        }
        try {
            $this->cache->put(self::COUNTS_KEY, $counts, self::COUNTS_TTL);
        } catch (Throwable $exception) {
            $this->valkey->failed($exception);
        }

        return $counts;
    }
}

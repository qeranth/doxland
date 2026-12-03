<?php

declare(strict_types=1);

namespace App\Http\Controllers\Admin;

use App\Auth\AdminAudit;
use App\Auth\FormInput;
use App\Auth\Text;
use App\Core\Admin\Moderation;
use App\Core\CoreFailure;
use App\Core\GroupsApi;
use App\Core\Ids;
use App\Models\User;
use App\Support\Metrics;
use App\Support\Refusals;
use App\Support\ValkeyHealth;
use Illuminate\Contracts\Cache\Repository as Cache;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\View\View;

final class GroupsController extends AdminController
{
    public function __construct(
        Moderation $moderation,
        AdminAudit $audit,
        Cache $cache,
        ValkeyHealth $valkey,
        private readonly GroupsApi $groups,
        private readonly Metrics $metrics,
    ) {
        parent::__construct($moderation, $audit, $cache, $valkey);
    }

    public function index(Request $request, ?string $cursor = null): View
    {
        $page = $this->groups->modList($this->actor($request), $cursor);

        return $this->page('admin.groups.index', [
            'items' => $page->items,
            'next' => $page->next === null ? null : route('admin.groups.after', ['cursor' => $page->next]),
        ], $request);
    }

    public function show(Request $request, string $gid): View
    {
        $found = $this->groups->modGroup($this->actor($request), GroupsApi::gid($gid)) ?? throw CoreFailure::notFound();
        $reporters = self::usernames(array_map(static fn (array $entry): ?string => $entry['report']->reporterId, $found['reports']));

        return $this->page('admin.groups.show', [
            'group' => $found['group'],
            'reports' => $found['reports'],
            'reporters' => $reporters,
            'audit' => [],
        ], $request);
    }

    public function close(Request $request, string $gid): RedirectResponse
    {
        $gid = GroupsApi::gid($gid);
        $reason = $this->reason($request);
        if ($reason === null || ! FormInput::confirmed($request)) {
            return $this->fail('admin.groups.show', ['gid' => $gid], Text::get('admin.errors.reason_and_confirm'));
        }
        $response = $this->groups->close($this->actor($request), $gid, $reason);
        if (! $response->ok()) {
            $this->metrics->increment('doxland_web_groups_total', ['action' => 'mod_close', 'result' => 'refused']);
            if (! Refusals::refusable($response)) {
                throw CoreFailure::from($response);
            }

            return $this->fail('admin.groups.show', ['gid' => $gid], Refusals::message($response));
        }
        $this->metrics->increment('doxland_web_groups_total', ['action' => 'mod_close', 'result' => 'done']);
        $this->record($request, 'group.close', 'group', $gid, ['reason' => $reason]);

        return $this->done($request, 'admin.groups.show', ['gid' => $gid], Text::forCode('admin.actions.done.group.', 'close', 'community.settings.saved'));
    }

    public function suspension(Request $request, string $username, string $action): RedirectResponse
    {
        if (! in_array($action, GroupsApi::MOD_ACTIONS, true)) {
            throw CoreFailure::notFound();
        }
        $username = Ids::username($username);
        $user = User::query()->where('username', $username)->first() ?? throw CoreFailure::notFound();
        $reason = $this->reason($request);
        if ($reason === null || ! FormInput::confirmed($request)) {
            return $this->fail('admin.users.show', ['username' => $username], Text::get('admin.errors.reason_and_confirm'));
        }
        $response = $this->groups->suspension($this->actor($request), $user->id, $action, $reason);
        $metric = $action === 'suspend' ? 'mod_suspend' : 'mod_lift';
        if (! $response->ok()) {
            $this->metrics->increment('doxland_web_groups_total', ['action' => $metric, 'result' => 'refused']);
            if (! Refusals::refusable($response)) {
                throw CoreFailure::from($response);
            }

            return $this->fail('admin.users.show', ['username' => $username], Refusals::message($response));
        }
        $this->metrics->increment('doxland_web_groups_total', ['action' => $metric, 'result' => 'done']);
        $this->record($request, $action === 'suspend' ? 'group.suspend' : 'group.unsuspend', 'user', $user->id, ['reason' => $reason]);

        return $this->done($request, 'admin.users.show', ['username' => $username], Text::forCode('admin.actions.done.group.', $action, 'community.settings.saved'));
    }
}

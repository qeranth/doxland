<?php

declare(strict_types=1);

namespace App\Http\Controllers\Admin;

use App\Auth\AdminAudit;
use App\Auth\FormInput;
use App\Auth\Text;
use App\Core\Admin\Moderation;
use App\Core\CoreFailure;
use App\Core\CrewsApi;
use App\Core\Ids;
use App\Support\CrewText;
use App\Support\Metrics;
use App\Support\Refusals;
use App\Support\ValkeyHealth;
use Illuminate\Contracts\Cache\Repository as Cache;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\View\View;

final class CrewsController extends AdminController
{
    public function __construct(
        Moderation $moderation,
        AdminAudit $audit,
        Cache $cache,
        ValkeyHealth $valkey,
        private readonly CrewsApi $crews,
        private readonly Metrics $metrics,
    ) {
        parent::__construct($moderation, $audit, $cache, $valkey);
    }

    public function index(Request $request, ?string $cursor = null): View
    {
        return $this->listing($request, null, $cursor);
    }

    public function status(Request $request, string $status, ?string $cursor = null): View
    {
        $status = match ($status) {
            'held' => 'held',
            'hidden' => 'hidden',
            'reported' => 'reported',
            default => throw CoreFailure::notFound(),
        };

        return $this->listing($request, $status, $cursor);
    }

    public function found(Request $request, string $prefix): View
    {
        if (preg_match(CrewsApi::PREFIX, $prefix) !== 1) {
            throw CoreFailure::notFound();
        }
        $page = $this->crews->modSearch($this->actor($request), $prefix);

        return $this->page('admin.crews.index', [
            'items' => $page->items,
            'status' => null,
            'prefix' => $prefix,
            'next' => null,
            'query' => $prefix,
        ], $request);
    }

    public function search(Request $request): RedirectResponse
    {
        $raw = $request->request->get('tag');
        $prefix = is_string($raw) ? mb_strtolower(trim($raw)) : '';
        if (preg_match(CrewsApi::PREFIX, $prefix) !== 1) {
            return $this->fail('admin.crews', [], Text::code('invalid'));
        }
        $tag = CrewText::tag($prefix);

        return $tag !== null && $request->request->get('exact') === '1'
            ? redirect()->route('admin.crews.show', ['tag' => $tag], 303)
            : redirect()->route('admin.crews.prefix', ['prefix' => $prefix], 303);
    }

    /** @param 'held'|'hidden'|'reported'|null $status */
    private function listing(Request $request, ?string $status, ?string $cursor): View
    {
        $page = $this->crews->modList($this->actor($request), $status, $cursor);
        $next = match (true) {
            $page->next === null => null,
            $status === null => route('admin.crews.after', ['cursor' => $page->next]),
            default => route('admin.crews.status.after', ['status' => $status, 'cursor' => $page->next]),
        };

        return $this->page('admin.crews.index', [
            'items' => $page->items,
            'status' => $status,
            'prefix' => null,
            'next' => $next,
            'query' => '',
        ], $request);
    }

    public function show(Request $request, string $tag): View
    {
        $crew = $this->crews->modCrew($this->actor($request), Ids::tag($tag)) ?? throw CoreFailure::notFound();

        return $this->page('admin.crews.show', [
            'crew' => ['id' => $crew['crew']->id] + $crew['crew']->view(),
            'owner' => $crew['owner'],
            'admins' => $crew['admins'],
            'reports' => $crew['reports'],
            'audit' => [],
        ], $request);
    }

    public function act(Request $request, string $tag, string $action): RedirectResponse
    {
        $tag = Ids::tag($tag);
        if (! in_array($action, CrewsApi::MOD_ACTIONS, true)) {
            throw CoreFailure::notFound();
        }
        if ($action === 'remove' && ! $this->actor($request)->isAdmin()) {
            throw CoreFailure::forbidden('admin_required');
        }
        $reason = $this->reason($request);
        if ($reason === null || ! FormInput::confirmed($request)) {
            return $this->fail('admin.crews.show', ['tag' => $tag], Text::get('admin.errors.reason_and_confirm'));
        }
        $response = $this->crews->moderate($this->actor($request), $tag, $action, $reason);
        if (! $response->ok()) {
            $this->metrics->increment('doxland_web_crews_total', ['action' => 'mod_'.str_replace('-', '_', $action), 'result' => 'refused']);
            if (! Refusals::refusable($response)) {
                throw CoreFailure::from($response);
            }

            return $this->fail('admin.crews.show', ['tag' => $tag], Refusals::message($response));
        }
        $this->metrics->increment('doxland_web_crews_total', ['action' => 'mod_'.str_replace('-', '_', $action), 'result' => 'done']);
        $this->record($request, 'crew.'.str_replace('-', '_', $action), 'crew', $tag, ['reason' => $reason]);
        $next = $response->json['tag'] ?? null;
        $landing = $action === 'remove' ? ['admin.crews', []] : ['admin.crews.show', ['tag' => is_string($next) && preg_match(CrewText::TAG, $next) === 1 ? $next : $tag]];

        return $this->done($request, $landing[0], $landing[1], Text::forCode('admin.actions.done.crew.', str_replace('-', '_', $action), 'community.settings.saved'));
    }
}

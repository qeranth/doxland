<?php

declare(strict_types=1);

namespace App\Http\Controllers\Admin;

use App\Auth\AdminAudit;
use App\Auth\FormInput;
use App\Auth\Text;
use App\Core\Actor;
use App\Core\Admin\Moderation;
use App\Core\CoreClient;
use App\Core\CoreFailure;
use App\Core\CoreUnavailable;
use App\Core\Data\PasteMeta;
use App\Http\Controllers\Public\RevisionController;
use App\Support\ValkeyHealth;
use App\Telegram\Data\TgAnnouncement;
use App\Telegram\TgClient;
use Illuminate\Contracts\Cache\Repository as Cache;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\View\View;

final class ChannelController extends AdminController
{
    public const STATE = 'tracking|queued|live|retracting|retracted|skipped|dropped';

    public function __construct(
        Moderation $moderation,
        AdminAudit $audit,
        Cache $cache,
        ValkeyHealth $valkey,
        private readonly TgClient $telegram,
        private readonly CoreClient $core,
    ) {
        parent::__construct($moderation, $audit, $cache, $valkey);
    }

    public function allAfter(Request $request, string $cursor): View
    {
        return $this->index($request, null, $cursor);
    }

    public function index(Request $request, ?string $state = null, ?string $cursor = null): View
    {
        $actor = $this->actor($request);
        $page = $this->telegram->announcements($actor, $state, $cursor);
        $next = null;
        if ($page['next'] !== null) {
            $next = $state === null
                ? route('admin.channel.after', ['cursor' => $page['next']])
                : route('admin.channel.state.after', ['state' => $state, 'cursor' => $page['next']]);
        }

        return $this->page('admin.channel', [
            'items' => $page['items'],
            'state' => $state,
            'next' => $next,
            'pastes' => $this->pastes($actor, array_map(static fn (TgAnnouncement $announcement): string => $announcement->pasteId, $page['items'])),
        ], $request);
    }

    public function suppress(Request $request, string $id): RedirectResponse
    {
        return $this->change($request, $id, true);
    }

    public function unsuppress(Request $request, string $id): RedirectResponse
    {
        return $this->change($request, $id, false);
    }

    private function change(Request $request, string $id, bool $suppress): RedirectResponse
    {
        $reason = FormInput::confirmed($request) ? $this->reason($request) : null;
        if ($reason === null) {
            return $this->fail('admin.pastes.show', ['id' => $id], Text::get('admin.errors.reason_and_confirm'));
        }
        $response = $this->moderation->suppressChannel($this->actor($request), $id, $reason, $suppress);
        $code = $response->errorCode();
        if ($response->status === 409 && ($code === 'duplicate' || $code === 'invalid_transition')) {
            return $this->fail('admin.pastes.show', ['id' => $id], Text::get('validation.codes.'.$code));
        }
        if ($response->status === 404) {
            return $this->fail('admin.pastes.show', ['id' => $id], Text::get('validation.codes.not_found'));
        }
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }
        $this->record($request, $suppress ? 'channel.suppress' : 'channel.unsuppress', 'paste', $id, ['reason' => $reason]);

        return $this->done($request, 'admin.pastes.show', ['id' => $id], Text::get($suppress ? 'admin.channel.suppressed' : 'admin.channel.unsuppressed'));
    }

    /**
     * @param  list<string>  $ids
     * @return array<string, PasteMeta|null>
     */
    private function pastes(Actor $actor, array $ids): array
    {
        $pastes = [];
        foreach (array_unique($ids) as $id) {
            try {
                $response = $this->core->get('/pastes/'.$id.'/meta', [], $actor);
                $pastes[$id] = $response->status === 200 ? RevisionController::paste($response, $id) : null;
            } catch (CoreUnavailable|CoreFailure) {
                $pastes[$id] = null;
            }
        }

        return $pastes;
    }
}

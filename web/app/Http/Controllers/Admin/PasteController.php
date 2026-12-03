<?php

declare(strict_types=1);

namespace App\Http\Controllers\Admin;

use App\Auth\FormInput;
use App\Auth\Text;
use App\Core\CoreFailure;
use App\Core\CoreResponse;
use App\Core\CoreUnavailable;
use App\Core\Data\Json;
use App\Core\Data\Note;
use App\Core\Data\Revision;
use App\Http\Controllers\Public\RevisionController;
use App\Telegram\TgClient;
use App\Telegram\TgUnavailable;
use Carbon\CarbonImmutable;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\View\View;

final class PasteController extends AdminController
{
    public const EXPIRIES = ['1d', '1w', '1M', 'never'];

    public function index(Request $request, ?string $status = null, ?string $cursor = null): View
    {
        $page = $this->moderation->pastes($this->actor($request), $status, $cursor);

        return $this->page('admin.pastes.index', [
            'status' => $status,
            'pastes' => $page->items,
            'next' => match (true) {
                $page->next === null => null,
                $status === null => route('admin.pastes.all.after', ['cursor' => $page->next]),
                default => route('admin.pastes.after', ['status' => $status, 'cursor' => $page->next]),
            },
        ], $request);
    }

    public function allAfter(Request $request, string $cursor): View
    {
        return $this->index($request, null, $cursor);
    }

    public function show(Request $request, string $id, TgClient $telegram): View
    {
        $actor = $this->actor($request);
        $detail = $this->moderation->paste($actor, $id);

        if ($detail->paste->id !== $id) {
            throw CoreUnavailable::malformed('paste');
        }
        try {
            $announcement = $telegram->announcement($actor, $id);
        } catch (TgUnavailable|CoreFailure) {
            $announcement = null;
        }

        return $this->page('admin.pastes.show', [
            'detail' => $detail,
            'paste' => $detail->paste,
            'comments' => $this->moderation->comments($actor, $id),
            'expiries' => self::EXPIRIES,
            'revisions' => $detail->revisions,
            'notes' => $detail->notes,
            'appeal' => $detail->appeal,
            'noteMax' => Note::BODY_MAX,
            'announcement' => $announcement,
        ], $request);
    }

    public function moderate(Request $request, string $id, string $action): RedirectResponse
    {
        $reason = $this->checkedReason($request);
        if ($reason === null) {
            return $this->fail('admin.pastes.show', ['id' => $id], Text::get('admin.errors.reason_and_confirm'));
        }
        $response = $this->moderation->pasteAction($this->actor($request), $id, $action, ['reason' => $reason]);

        return $this->finish($request, $response, $id, 200, 'paste.'.$action, 'paste', $id, ['reason' => $reason]);
    }

    public function pin(Request $request, string $id): RedirectResponse
    {
        $response = $this->moderation->pasteAction($this->actor($request), $id, 'pin', []);

        return $this->finish($request, $response, $id, 204, 'paste.pin', 'paste', $id);
    }

    public function unpin(Request $request, string $id): RedirectResponse
    {
        $response = $this->moderation->pasteAction($this->actor($request), $id, 'unpin', []);

        return $this->finish($request, $response, $id, 204, 'paste.unpin', 'paste', $id);
    }

    public function purge(Request $request, string $id): RedirectResponse
    {
        $reason = $this->checkedReason($request);
        if ($reason === null) {
            return $this->fail('admin.pastes.show', ['id' => $id], Text::get('admin.errors.reason_and_confirm'));
        }
        $response = $this->moderation->pasteAction($this->actor($request), $id, 'purge', ['reason' => $reason]);

        return $this->finish($request, $response, $id, 200, 'paste.purge', 'paste', $id, ['reason' => $reason]);
    }

    public function block(Request $request, string $id): RedirectResponse
    {
        $reason = $this->checkedReason($request);
        if ($reason === null) {
            return $this->fail('admin.pastes.show', ['id' => $id], Text::get('admin.errors.reason_and_confirm'));
        }
        $response = $this->moderation->pasteAction($this->actor($request), $id, 'block', ['reason' => $reason]);
        $entries = $response->status === 201 ? count(Json::list($response->json, 'entries')) : 0;

        return $this->finish($request, $response, $id, 201, 'blocklist.add', 'paste', $id, ['reason' => $reason, 'entries' => $entries]);
    }

    public function banCreator(Request $request, string $id): RedirectResponse
    {
        $reason = $this->checkedReason($request);
        $expiry = FormInput::choice($request, 'expires', self::EXPIRIES);
        if ($reason === null || $expiry === null) {
            return $this->fail('admin.pastes.show', ['id' => $id], Text::get('admin.errors.reason_and_confirm'));
        }
        $response = $this->moderation->pasteAction($this->actor($request), $id, 'ban-creator', [
            'reason' => $reason,
            'expires_at' => self::expiresAt($expiry),
        ]);
        $banId = $response->status === 201 ? Json::string(Json::object($response->json, 'ban'), 'id', Json::UUID) : null;

        return $this->finish($request, $response, $id, 201, 'ban.add', 'paste', $id, ['reason' => $reason, 'expires' => $expiry, 'ban_id' => $banId]);
    }

    public function removeRevision(Request $request, string $id, string $n): RedirectResponse
    {
        $revision = RevisionController::number($n);
        $reason = $this->checkedReason($request);
        if ($reason === null) {
            return $this->fail('admin.pastes.show', ['id' => $id], Text::get('admin.errors.reason_and_confirm'));
        }
        $response = $this->moderation->removeRevision($this->actor($request), $id, $revision, $reason);
        if ($response->status === 200) {
            $removed = Revision::fromArray(Json::object($response->json, 'revision'));
            if ($removed->pasteId !== $id || $removed->revision !== $revision || ! $removed->isRemoved()) {
                throw CoreUnavailable::malformed('revision');
            }
        }

        return $this->finish($request, $response, $id, 200, 'revision.remove', 'paste', $id, ['revision' => $revision, 'reason' => $reason]);
    }

    public static function expiresAt(string $expiry): ?string
    {
        $now = CarbonImmutable::now('UTC');
        $at = match ($expiry) {
            '1d' => $now->addDay(),
            '1w' => $now->addWeek(),
            '1M' => $now->addDays(30),
            default => null,
        };

        return $at?->format('Y-m-d\TH:i:s\Z');
    }

    private function checkedReason(Request $request): ?string
    {
        return FormInput::confirmed($request) ? $this->reason($request) : null;
    }

    /** @param array<string, string|int|bool|null> $details */
    private function finish(
        Request $request,
        CoreResponse $response,
        string $id,
        int $expected,
        string $action,
        string $targetType,
        string $targetId,
        array $details = [],
    ): RedirectResponse {
        if ($response->status === $expected) {
            $this->record($request, $action, $targetType, $targetId, $details);

            return $this->done($request, 'admin.pastes.show', ['id' => $id], Text::get('admin.actions.done.'.$action));
        }
        if ($response->status === 409) {
            return $this->fail('admin.pastes.show', ['id' => $id], Text::forCode('admin.errors.conflict.', $response->errorCode(), 'admin.errors.conflict.other'));
        }

        throw CoreFailure::from($response);
    }
}

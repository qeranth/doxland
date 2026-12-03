<?php

declare(strict_types=1);

namespace App\Http\Controllers\Admin;

use App\Auth\FormInput;
use App\Auth\Text;
use App\Core\CoreFailure;
use App\Core\CoreUnavailable;
use App\Core\Data\Appeal;
use App\Core\Data\Json;
use App\Core\Data\PasteMeta;
use App\Support\TextField;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\View\View;

final class AppealController extends AdminController
{
    public function index(Request $request, string $status = 'open', ?string $cursor = null): View
    {
        $page = $this->moderation->appeals($this->actor($request), $status, $cursor);
        foreach ($page->items as $appeal) {
            if ($appeal->status !== $status) {
                throw CoreUnavailable::malformed('appeal');
            }
        }

        return $this->page('admin.appeals.index', [
            'status' => $status,
            'appeals' => $page->items,
            'statuses' => Appeal::STATUSES,
            'next' => $page->next === null ? null : route('admin.appeals.after', ['status' => $status, 'cursor' => $page->next]),
        ], $request);
    }

    public function show(Request $request, string $uuid): View
    {
        $actor = $this->actor($request);
        $detail = $this->moderation->appeal($actor, $uuid);
        if ($detail->appeal->id !== $uuid) {
            throw CoreUnavailable::malformed('appeal');
        }

        $preview = null;
        if ($detail->paste !== null) {
            try {
                $preview = $this->moderation->paste($actor, $detail->paste->id)->preview;
            } catch (CoreFailure) {
                $preview = null;
            }
        }

        return $this->page('admin.appeals.show', [
            'detail' => $detail,
            'appeal' => $detail->appeal,
            'paste' => $detail->paste,
            'preview' => $preview,
            'reports' => $detail->reports,
            'flags' => $detail->flags,
            'notes' => $this->moderation->notes($actor, 'paste', $detail->appeal->pasteId, null)->items,
            'noteMax' => Appeal::NOTE_MAX,
        ], $request);
    }

    public function decide(Request $request, string $uuid): RedirectResponse
    {
        $decision = FormInput::choice($request, 'decision', ['grant', 'deny']);
        $note = TextField::block($request->request->get('note'), $decision === 'deny' ? 1 : 0, Appeal::NOTE_MAX);
        if ($decision === null || ! $note->ok() || ! FormInput::confirmed($request)) {
            return $this->fail('admin.appeals.show', ['uuid' => $uuid], Text::get($decision === 'deny' ? 'admin.appeals.deny_needs_note' : 'admin.appeals.decision_invalid'));
        }
        $response = $this->moderation->decideAppeal($this->actor($request), $uuid, $decision, (string) $note->value);
        if ($response->status === 200) {
            $appeal = Appeal::fromArray(Json::object($response->json, 'appeal'), true);
            $paste = PasteMeta::fromArray(Json::object($response->json, 'paste'));
            if ($appeal->id !== $uuid || $paste->id !== $appeal->pasteId) {
                throw CoreUnavailable::malformed('appeal');
            }
            $this->record($request, 'appeal.'.$decision, 'appeal', $uuid, [
                'paste_id' => $appeal->pasteId,
                'restored' => $decision === 'grant' && $paste->status === 'active',
            ]);

            return $this->done($request, 'admin.appeals.show', ['uuid' => $uuid], Text::get('admin.appeals.'.($decision === 'grant' ? 'granted' : 'denied')));
        }
        if ($response->status === 409) {
            return $this->fail('admin.appeals.show', ['uuid' => $uuid], Text::forCode('admin.errors.conflict.', $response->errorCode(), 'admin.errors.conflict.other'));
        }
        if ($response->status === 422) {
            return $this->fail('admin.appeals.show', ['uuid' => $uuid], Text::get('admin.appeals.decision_invalid'));
        }

        throw CoreFailure::from($response);
    }
}

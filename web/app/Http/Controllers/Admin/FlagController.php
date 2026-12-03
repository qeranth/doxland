<?php

declare(strict_types=1);

namespace App\Http\Controllers\Admin;

use App\Auth\FormInput;
use App\Auth\Text;
use App\Core\CoreFailure;
use App\Core\Data\PasteMeta;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\View\View;

final class FlagController extends AdminController
{
    public function index(Request $request, string $status = 'open', ?string $cursor = null): View
    {
        $page = $this->moderation->flags($this->actor($request), $status, $cursor);

        return $this->page('admin.flags.index', [
            'status' => $status,
            'flags' => $page->items,
            'next' => $page->next === null ? null : route('admin.flags.after', ['status' => $status, 'cursor' => $page->next]),
        ], $request);
    }

    public function show(Request $request, string $uuid): View
    {
        $detail = $this->moderation->flag($this->actor($request), $uuid);
        $paste = $detail['paste'] ?? null;
        $preview = null;
        if ($paste instanceof PasteMeta && ! $paste->encrypted && $paste->status !== 'deleted') {
            try {
                $preview = $this->moderation->paste($this->actor($request), $paste->id)->preview;
            } catch (CoreFailure) {
                $preview = null;
            }
        }

        return $this->page('admin.flags.show', $detail + ['preview' => $preview], $request);
    }

    public function resolve(Request $request, string $uuid): RedirectResponse
    {
        $note = $this->note($request);
        $decision = FormInput::choice($request, 'decision', ['hide', 'remove', 'right', 'wrong']);
        $status = $decision === null
            ? FormInput::choice($request, 'status', ['confirmed', 'dismissed'])
            : ($decision === 'wrong' ? 'dismissed' : 'confirmed');
        if ($status === null || $note === null || ($decision !== null && ! FormInput::confirmed($request))) {
            return $this->fail('admin.flags.show', ['uuid' => $uuid], Text::get('admin.errors.note_invalid'));
        }
        if ($decision === 'hide' || $decision === 'remove') {
            $flag = $this->moderation->flag($this->actor($request), $uuid)['flag'];
            if ($flag->status !== 'open') {
                return $this->fail('admin.flags.show', ['uuid' => $uuid], Text::get('admin.errors.already_closed'));
            }
            $reason = $note !== '' ? $note : 'warning '.$uuid;
            $acted = $this->moderation->pasteAction($this->actor($request), $flag->pasteId, $decision, ['reason' => $reason]);
            if (! $acted->ok()) {
                if ($acted->status === 404 || $acted->status === 409) {
                    return $this->fail('admin.flags.show', ['uuid' => $uuid], Text::forCode('admin.errors.conflict.', $acted->errorCode(), 'admin.errors.conflict.other'));
                }

                throw CoreFailure::from($acted);
            }
            $this->record($request, 'paste.'.$decision, 'paste', $flag->pasteId, ['reason' => $reason, 'flag' => $uuid]);
        }
        $response = $this->moderation->resolveFlag($this->actor($request), $uuid, $status, $note);
        if ($response->status === 200) {
            $this->record($request, $status === 'confirmed' ? 'flag.confirm' : 'flag.dismiss', 'flag', $uuid, ['note' => $note]);

            return $this->done($request, 'admin.flags.show', ['uuid' => $uuid], Text::get('admin.flags.'.$status));
        }
        if ($decision === 'hide' || $decision === 'remove') {
            return $this->fail('admin.flags.show', ['uuid' => $uuid], Text::get('admin.decide.partial'));
        }
        if ($response->status === 409) {
            return $this->fail('admin.flags.show', ['uuid' => $uuid], Text::get('admin.errors.already_closed'));
        }

        throw CoreFailure::from($response);
    }
}

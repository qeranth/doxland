<?php

declare(strict_types=1);

namespace App\Http\Controllers\Admin;

use App\Auth\FormInput;
use App\Auth\Text;
use App\Core\CoreFailure;
use App\Core\CoreUnavailable;
use App\Http\Middleware\SecurityHeaders;
use App\Models\User;
use App\Support\Http\Secrets;
use App\View\JsonScript;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\View\View;

final class ReportController extends AdminController
{
    public const DECISIONS = ['hide', 'remove', 'delete', 'nothing'];

    public function index(Request $request, string $status = 'open', ?string $cursor = null): View
    {
        $page = $this->moderation->reports($this->actor($request), $status, $cursor);

        return $this->page('admin.reports.index', [
            'status' => $status,
            'target' => null,
            'reports' => $page->items,
            'next' => $page->next === null ? null : route('admin.reports.after', ['status' => $status, 'cursor' => $page->next]),
        ], $request);
    }

    public function target(Request $request, string $target, ?string $cursor = null): View
    {
        $page = $this->moderation->reports($this->actor($request), 'open', $cursor, $target);
        foreach ($page->items as $report) {
            if ($report->target() !== $target && ! ($target === 'paste' && $report->target() === 'comment')) {
                throw CoreUnavailable::malformed('target');
            }
        }

        return $this->page('admin.reports.index', [
            'status' => 'open',
            'target' => $target,
            'reports' => $page->items,
            'next' => $page->next === null ? null : route('admin.reports.target.after', ['target' => $target, 'cursor' => $page->next]),
        ], $request);
    }

    public function show(Request $request, string $uuid): View
    {
        $detail = $this->moderation->report($this->actor($request), $uuid);
        $report = $detail['report'];
        if ($report->id !== $uuid) {
            throw CoreUnavailable::malformed('report');
        }
        $reporter = $report->reporterId === null ? null : User::query()->find($report->reporterId);
        $token = $report->status === 'open' ? $report->reviewToken : null;
        $paste = $detail['paste'];
        $envelope = null;
        $photoCap = null;
        if ($token !== null && $paste !== null && $paste->encrypted && $report->attId !== null) {
            $photoCap = $this->moderation->reviewPhotoCap($this->actor($request), $paste->id, $report->attId);
            SecurityHeaders::allowBlobImages($request);
        } elseif ($token !== null && $paste !== null && $paste->encrypted) {
            $envelope = $report->commentId === null
                ? $this->moderation->reviewEnvelope($this->actor($request), $paste->id, $token)
                : $this->moderation->reviewComment($this->actor($request), $paste->id, $report->commentId);
        }
        if ($token !== null) {
            SecurityHeaders::allowCryptoWorker($request);
            Secrets::carry($request, 'review_token');
        }
        $evidence = $detail['evidence'];
        if ($evidence !== null) {
            SecurityHeaders::allowCryptoWorker($request);
            SecurityHeaders::allowBlobImages($request);
            Secrets::carry($request, 'dm_evidence');
        }

        $preview = null;
        if ($paste !== null && ! $paste->encrypted && $paste->status !== 'deleted') {
            try {
                $preview = $this->moderation->paste($this->actor($request), $paste->id)->preview;
            } catch (CoreFailure) {
                $preview = null;
            }
        }
        $targetUser = $report->targetUserId === null ? null : User::query()->find($report->targetUserId);

        unset($detail['evidence']);

        return $this->page('admin.reports.show', $detail + [
            'preview' => $preview,
            'targetUser' => $targetUser instanceof User ? $targetUser : null,
            'reporterName' => $reporter instanceof User ? $reporter->username : null,
            'reviewToken' => $token === null ? null : JsonScript::encode($token),
            'reviewEnvelope' => $envelope === null ? null : JsonScript::encode($envelope),
            'reviewPhoto' => $token === null || $photoCap === null ? null : JsonScript::encode(['token' => $token, 'cap' => $photoCap]),
            'evidence' => $evidence === null ? null : JsonScript::encode($evidence),
            'cryptoWorker' => $token !== null || $evidence !== null,
        ], $request);
    }

    public function resolve(Request $request, string $uuid): RedirectResponse
    {
        $note = $this->note($request);
        if ($note === null) {
            return $this->fail('admin.reports.show', ['uuid' => $uuid], Text::get('admin.errors.note_invalid'));
        }
        $decision = FormInput::choice($request, 'decision', self::DECISIONS);
        $status = FormInput::choice($request, 'status', ['resolved', 'dismissed']);
        if ($decision !== null) {
            if (! FormInput::confirmed($request)) {
                return $this->fail('admin.reports.show', ['uuid' => $uuid], Text::get('admin.errors.reason_and_confirm'));
            }
            $acted = $this->act($request, $uuid, $decision, $note);
            if ($acted !== null) {
                return $acted;
            }
            $status = $decision === 'nothing' ? 'dismissed' : 'resolved';
        }
        if ($status === null) {
            return $this->fail('admin.reports.show', ['uuid' => $uuid], Text::get('admin.errors.note_invalid'));
        }
        $response = $this->moderation->resolveReport($this->actor($request), $uuid, $status, $note);
        if ($response->status === 200) {
            $this->record($request, $status === 'resolved' ? 'report.resolve' : 'report.dismiss', 'report', $uuid, ['note' => $note]);

            return $this->done($request, 'admin.reports.show', ['uuid' => $uuid], Text::get('admin.reports.'.$status));
        }
        if ($decision !== null && $decision !== 'nothing') {
            return $this->fail('admin.reports.show', ['uuid' => $uuid], Text::get('admin.decide.partial'));
        }
        if ($response->status === 409) {
            return $this->fail('admin.reports.show', ['uuid' => $uuid], Text::get('admin.errors.already_closed'));
        }

        throw CoreFailure::from($response);
    }

    private function act(Request $request, string $uuid, string $decision, string $note): ?RedirectResponse
    {
        if ($decision === 'nothing') {
            return null;
        }
        $actor = $this->actor($request);
        $detail = $this->moderation->report($actor, $uuid);
        $report = $detail['report'];
        if ($report->id !== $uuid) {
            throw CoreUnavailable::malformed('report');
        }
        if ($report->status !== 'open') {
            return $this->fail('admin.reports.show', ['uuid' => $uuid], Text::get('admin.errors.already_closed'));
        }
        $reason = $note !== '' ? $note : 'report '.$uuid;
        $target = $report->target();
        [$response, $action, $type, $id] = match (true) {
            $target === 'paste' && in_array($decision, ['hide', 'remove'], true) && $report->pasteId !== null => [$this->moderation->pasteAction($actor, $report->pasteId, $decision, ['reason' => $reason]), 'paste.'.$decision, 'paste', $report->pasteId],
            $target === 'comment' && in_array($decision, ['hide', 'delete'], true) && $report->commentId !== null => [$this->moderation->commentAction($actor, $report->commentId, $decision, $reason), 'comment.'.$decision, 'comment', $report->commentId],
            $target === 'collection' && $decision === 'hide' && $report->collectionId !== null => [$this->moderation->collectionAction($actor, $report->collectionId, 'hide', $reason), 'collection.hide', 'collection', $report->collectionId],
            default => [null, '', '', ''],
        };
        if ($response === null) {
            return $this->fail('admin.reports.show', ['uuid' => $uuid], Text::get('admin.decide.not_possible'));
        }
        if (! $response->ok()) {
            if ($response->status === 404 || $response->status === 409) {
                return $this->fail('admin.reports.show', ['uuid' => $uuid], Text::forCode('admin.errors.conflict.', $response->errorCode(), 'admin.errors.conflict.other'));
            }

            throw CoreFailure::from($response);
        }
        $this->record($request, $action, $type, $id, ['reason' => $reason, 'report' => $uuid]);

        return null;
    }
}

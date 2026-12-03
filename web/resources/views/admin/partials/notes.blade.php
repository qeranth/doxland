@use('App\View\Format')
<section class="notes-block" aria-labelledby="notes-title">
<h3 id="notes-title">{{ __('admin.notes.title') }} ({{ Format::number(count($notes)) }})</h3>
<p class="hint">{{ __('admin.notes.hint') }}</p>
@if ($notes !== [])
<div class="notes">
@foreach ($notes as $note)
<article class="note" id="note-{{ $note->id }}">
<div class="comment-head"><x-name :user="$note->authorRef ?? null" :name="$note->authorName" context="admin" /><span>· {{ Format::timeTag($note->createdAt) }}</span></div>
<div class="comment-body" dir="auto">{{ $note->body }}</div>
<form method="post" action="{{ route('admin.notes.destroy', ['uuid' => $note->id]) }}" class="inline-act">
@csrf
<button type="submit" class="sr-only" disabled tabindex="-1" aria-hidden="true"></button>
<input type="text" name="reason" required maxlength="500" autocomplete="off" aria-label="{{ __('admin.notes.delete_reason_label', ['author' => $note->authorName]) }}" placeholder="{{ __('admin.common.reason') }}">
<label class="check"><input type="checkbox" name="confirm" value="1" required>{{ __('admin.common.confirm_short') }}</label>
<x-button danger data-confirm="{{ __('admin.notes.delete_confirm', ['author' => $note->authorName]) }}">{{ __('admin.notes.delete') }}</x-button>
</form>
</article>
@endforeach
</div>
@else
<p class="empty-box">{{ __('admin.notes.none') }}</p>
@endif
@if (($noteTarget ?? null) !== null)
<form method="post" action="{{ $noteTarget }}" class="pform">
@csrf
<div class="fields">
<label for="note-body">{{ __('admin.notes.add') }}</label>
<div class="ctl">
<textarea id="note-body" name="body" rows="3" required maxlength="2000" data-remaining dir="auto" aria-describedby="note-body-hint"></textarea>
<span class="hint" id="note-body-hint">{{ __('admin.notes.body_hint') }}</span>
</div>
<div class="after acts"><x-button>{{ __('admin.notes.submit') }}</x-button></div>
</div>
</form>
@endif
</section>

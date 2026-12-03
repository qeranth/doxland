@php
    $cfSealed = $paste->encrypted && $paste->e2e !== null;
    $cfParent = $parent ?? null;
    $cfDraft = $cfParent === null && ! $cfSealed && is_string(session('comment_draft')) ? session('comment_draft') : '';
    $cfErrors = $cfParent === null ? $errors->get('body') : [];
@endphp
<form method="post" action="{{ route('comment.store', ['id' => $paste->id]) }}" class="form comment-form" @if ($paste->encrypted) data-keep-fragment @endif @if ($cfSealed) data-e2e-comment-form @endif @if ($cfParent !== null) data-reply="{{ $cfParent->authorName }}" @endif>
@csrf
<x-form-token :token="$formToken" />
@if ($cfParent !== null)
<input type="hidden" name="parent_id" value="{{ $cfParent->id }}">
@endif
@if ($cfSealed)
<input type="hidden" name="encrypted" value="1">
<input type="hidden" name="body" value="" data-e2e-sealed>
@endif
<label for="{{ $formId }}">{{ $cfParent !== null ? __('public.comments.replying', ['name' => $cfParent->authorName]) : __('public.comments.add') }}</label>
<textarea id="{{ $formId }}" @unless ($cfSealed) name="body" data-mentions placeholder="{{ __('public.comments.mention_hint') }}" @endunless class="comment-input" rows="4" maxlength="2000" required data-remaining @if ($cfSealed) data-e2e-plain spellcheck="false" autocorrect="off" autocapitalize="off" autocomplete="off" @endif @if ($cfErrors !== []) aria-invalid="true" aria-describedby="{{ $formId }}-error" @endif>
{{ $cfDraft }}</textarea>
<x-field-error id="{{ $formId }}-error" :messages="$cfErrors" />
@if ($cfSealed)
<p class="hint">{{ __('public.comments.encrypted_hint') }}</p>
<noscript><p class="notice notice-error">[!] {{ __('public.comments.encrypted_nojs') }}</p></noscript>
@endif
<div class="submit"><x-button :primary="$primary === true">{{ __('public.comments.submit') }}</x-button>@if ($cfSealed)<span class="status" data-e2e-comment-status aria-live="polite"></span>@endif</div>
</form>

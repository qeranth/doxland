@use('App\View\Format')
@use('Illuminate\Support\Facades\Lang')
@use('Illuminate\Support\HtmlString')
@extends('layouts.site')

@section('title', __('public.edit.title'))
@section('robots', 'noindex, nofollow')

@section('modules', 'paste-new')

@php
    $v2 = $paste->encrypted && $paste->e2e !== null;
    $messages = static fn (string $field): array => array_map(
        static fn (string $code): string => __('validation.codes.'.$code, ['field' => __('public.edit.fields.'.$field)]),
        $fieldErrors[$field] ?? [],
    );
    $editValues = $values + [
        'display' => $v2 ? 'auto' : $paste->display,
        'syntax' => $paste->syntax,
        'expiry' => 'keep',
        'visibility' => $paste->visibility,
        'comments_enabled' => $paste->commentsEnabled,
    ];
    $editSyntaxes = $v2 ? $syntaxes : ['auto' => __('public.new.fields.syntax_auto')] + $syntaxes;
    $remaining = max(0, 100 - $paste->revision);
    $summary = [];
    $summaryFields = ['title' => 'title', 'content' => 'content', 'visibility' => 'visibility', 'expiry' => 'expiry', 'display' => 'display', 'syntax' => 'syntax', 'message' => 'message'];
    foreach ($summaryFields as $field => $anchor) {
        foreach ($messages($field) as $message) {
            $summary[] = ['field' => $anchor, 'message' => $message];
        }
    }
    $formCodes = array_map(static fn (string $code): string => Lang::has('public.edit.errors.'.$code) ? $code : 'invalid', array_diff($fieldErrors['_form'] ?? [], is_string($conflictDiff ?? null) ? ['revision_conflict'] : []));
    if (array_diff(array_keys($fieldErrors ?? []), [...array_keys($summaryFields), '_form', 'form_token', 'e2e', 'revisions']) !== []) {
        $formCodes[] = 'invalid';
    }
@endphp

@section('content')
@include('account.partials.keyring-island')
<h2>{{ __('public.edit.title') }}</h2>
<p class="share-title"><a href="{{ route('paste.show', ['id' => $paste->id]) }}" data-keep-fragment>@if ($paste->encrypted)<bdi data-e2e-title>{{ __('public.e2e.untitled_wait') }}</bdi>@else<bdi>{{ Format::title($paste) }}</bdi>@endif</a> <span class="meta">· {{ trans_choice('public.edit.remaining', $remaining, ['count' => Format::number($remaining)]) }}</span></p>
@if (is_string($conflictDiff ?? null))
<x-notice type="error">{{ Format::rich('public.edit.conflict', [
    'revision' => $paste->revision,
    'diff' => new HtmlString('<span class="nowrap"><a href="'.e($conflictDiff).'" data-keep-fragment>[&nbsp;'.e(__('public.edit.conflict_diff')).'&nbsp;]</a></span>'),
]) }}</x-notice>
@endif
@foreach (array_unique($formCodes) as $code)
<x-notice type="error">{{ __('public.edit.errors.'.$code, ['seconds' => Format::number($retryAfter ?? 60)]) }}</x-notice>
@endforeach
@foreach ($fieldErrors['form_token'] ?? [] as $code)
<x-notice type="error">{{ __('validation.codes.'.$code) }}</x-notice>
@endforeach
@include('paste.partials.tier-limits', ['fieldsMeta' => $fieldsMeta ?? []])
@foreach (['e2e', 'revisions'] as $field)
@foreach ($messages($field) as $message)
<x-notice type="error">{{ $message }}</x-notice>
@endforeach
@endforeach
@if ($summary !== [])
<x-error-summary :text="__('public.edit.errors.fields')" :items="$summary" />
@endif
<form method="post" action="{{ route('paste.update', ['id' => $paste->id]) }}" id="paste-form" class="form form-paste" data-content-max="{{ $contentMax }}" data-keep-fragment @if ($v2) data-e2e-edit @endif>
@csrf
<x-form-token :token="$formToken ?? null" />
<input type="hidden" name="base_revision" value="{{ $baseRevision }}">
@if ($v2)
<input type="hidden" name="title" value="">
<input type="hidden" name="content" value="" data-e2e-sealed>
<input type="hidden" name="display" value="auto">
<input type="hidden" name="syntax" value="text">
<input type="hidden" name="message" value="">
<input type="hidden" name="e2e" value="">
<p class="meta" data-e2e-status role="status" aria-live="polite">{{ __('public.edit.e2e_status') }}</p>
<noscript><p class="notice notice-info">[*] {{ __('public.edit.e2e_nojs') }}</p></noscript>
<div class="e2e-progress" data-e2e-progress hidden><span data-e2e-progress-text aria-live="polite"></span><button type="button" class="linkish" data-e2e-cancel>[&nbsp;{{ __('public.e2e.cancel') }}&nbsp;]</button></div>
<div class="field" data-e2e-unlock hidden>
<label for="e2e-pass">{{ __('public.e2e.password') }}</label>
<span class="inline-ctl"><input type="password" id="e2e-pass" autocomplete="off" spellcheck="false" autocapitalize="off" autocorrect="off" maxlength="1024"><x-button type="button" data-e2e-unlock-submit>{{ __('public.e2e.unlock') }}</x-button></span>
</div>
@endif
<div class="field">
<label for="title">{{ __('public.edit.fields.title') }}</label>
<input type="text" id="title" @unless ($v2) name="title" value="{{ $values['title'] ?? '' }}" @endunless maxlength="120" autocomplete="off" spellcheck="false" dir="auto" @if ($v2) autocorrect="off" autocapitalize="off" data-e2e-plain disabled @endif @if ($messages('title') !== []) aria-invalid="true" aria-describedby="title-error" @endif>
<x-field-error id="title-error" :messages="$messages('title')" />
</div>
<div class="field">
<label for="content" class="sr-only">{{ __('public.edit.fields.content') }}</label>
<textarea id="content" @unless ($v2) name="content" @endunless class="paste-input" dir="ltr" rows="14" cols="80" required spellcheck="false" autocapitalize="off" autocomplete="off" @if ($v2) autocorrect="off" data-e2e-plain disabled @endif @if ($messages('content') !== []) aria-invalid="true" aria-describedby="content-error" @endif>
@unless ($v2){{ $values['content'] ?? '' }}@endunless</textarea>
<x-field-error id="content-error" :messages="$messages('content')" />
</div>
@include('paste.partials.photos-form', ['guest' => false])
@if (($photosIsland ?? null) instanceof HtmlString)
<script type="application/json" id="doxland-photos">{{ $photosIsland }}</script>
@endif
@include('paste.partials.who', ['whoMode' => $paste->encrypted ? 'protected' : 'public', 'who' => $editValues['visibility'], 'canPrivate' => true, 'whoErrors' => $messages('visibility')])
@include('paste.partials.options', ['optionsMode' => 'edit', 'optionsProtected' => $v2, 'values' => $editValues, 'syntaxes' => $editSyntaxes])
@if ($v2 && ($envelope ?? null) !== null)
<script type="application/json" id="doxland-e2e-envelope">{{ $envelope }}</script>
@endif
<div class="submit">
<x-button :primary="true">{{ __('public.edit.submit') }}</x-button>
<a href="{{ route('paste.show', ['id' => $paste->id]) }}" data-keep-fragment>[&nbsp;{{ __('public.edit.cancel') }}&nbsp;]</a>
<span class="status" data-form-status aria-live="polite"></span>
</div>
</form>
@unless ($paste->encrypted)
<form method="post" action="{{ route('paste.fork', ['id' => $paste->id]) }}" id="make-copy" hidden>@csrf<input type="hidden" name="revision" value="{{ $paste->revision }}"></form>
@endunless
@endsection

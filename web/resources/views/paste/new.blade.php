@use('Illuminate\Support\Facades\Lang')
@use('Illuminate\Support\Facades\Vite')
@extends('layouts.site')

@section('title', __('public.new.title'))

@section('modules', 'paste-new')

@php
    $messages = static fn (string $field): array => array_map(
        static fn (string $code): string => __('validation.codes.'.$code, ['field' => __('public.new.fields.'.$field)]),
        $fieldErrors[$field] ?? [],
    );
    $forkId = is_array($fork ?? null) && is_string($fork['id'] ?? null) && preg_match('/\A[0-9A-Za-z]{12}\z/', $fork['id']) === 1 ? $fork['id'] : null;
    $forkRevision = $forkId !== null && is_numeric($fork['revision'] ?? null) ? (int) $fork['revision'] : null;
    $forking = $forkId !== null && $forkRevision !== null && $forkRevision >= 1 && $forkRevision <= 100;
    $forkEncrypted = $forking && ($forkEnvelope ?? null) !== null;
    $contestEntry = is_array($contest ?? null) && is_string($contest['week'] ?? null) && is_string($contest['theme'] ?? null) ? $contest : null;
    $summaryFields = ['title' => 'title', 'content' => 'content', 'visibility' => 'visibility', 'expiry' => 'expiry', 'display' => 'display', 'syntax' => 'syntax', 'max_views' => 'max_views', 'burn_after_read' => 'options', 'comments_enabled' => 'options'];
    $summary = [];
    foreach ($summaryFields as $field => $anchor) {
        foreach ($messages($field) as $message) {
            $summary[] = ['field' => $anchor, 'message' => $message];
        }
    }
    $titleValue = is_string($values['title'] ?? null) && $values['title'] !== '' ? $values['title'] : (is_string($termTitle ?? null) ? $termTitle : '');
    $formCodes = array_map(static fn (string $code): string => Lang::has('public.new.errors.'.$code) ? $code : 'invalid', $fieldErrors['_form'] ?? []);
    if (array_diff(array_keys($fieldErrors ?? []), [...array_keys($summaryFields), '_form', 'form_token', 'fork_of', 'encrypted', 'e2e']) !== []) {
        $formCodes[] = 'invalid';
    }
@endphp

@section('content')
@include('account.partials.keyring-island')
<h2>{{ __('public.new.title') }}</h2>
@foreach (array_unique($formCodes) as $code)
<x-notice type="error">{{ __('public.new.errors.'.$code, ['seconds' => $retryAfter ?? 0]) }}</x-notice>
@endforeach
@foreach ($fieldErrors['form_token'] ?? [] as $code)
<x-notice type="error">{{ __('validation.codes.'.$code) }}</x-notice>
@endforeach
@include('paste.partials.tier-limits', ['fieldsMeta' => $fieldsMeta ?? []])
@foreach (['fork_of', 'encrypted', 'e2e'] as $field)
@foreach ($messages($field) as $message)
<x-notice type="error">{{ $message }}</x-notice>
@endforeach
@endforeach
@if ($summary !== [])
<x-error-summary :text="__('public.new.errors.fields')" :items="$summary" />
@endif
@if ($forking)
<x-notice type="info" class="fork-bar">{{ __('public.fork.banner', ['title' => $forkId]) }} <a href="{{ route('paste.new') }}">[&nbsp;{{ __('public.fork.cancel') }}&nbsp;]</a></x-notice>
@endif
@if ($contestEntry !== null)
<x-notice type="info">{{ __('public.new.contest', ['theme' => __('community.contest.themes.'.$contestEntry['theme'])]) }} <a href="{{ route('paste.new') }}">[&nbsp;{{ __('public.new.contest_cancel') }}&nbsp;]</a></x-notice>
@endif
<form method="post" action="{{ route('paste.store') }}" id="paste-form" class="form form-paste" data-content-max="{{ $contentMax }}" data-e2e @if ($forkEncrypted) data-e2e-fork data-e2e-required @endif @if ($contestEntry !== null) data-contest-entry="{{ $contestEntry['week'] }}" @endif @if ($powRequired) data-pow-scope="paste" data-pow-worker="{{ Vite::asset('resources/ts/workers/pow.worker.ts') }}" data-pow-challenge="{{ $challenge?->challenge ?? '' }}" @endif>
@csrf
<x-form-token :token="$formToken ?? null" />
<input type="hidden" name="encrypted" value="0">
@if ($forking)
<input type="hidden" name="fork_of" value="{{ $forkId }}">
<input type="hidden" name="fork_rev" value="{{ $forkRevision }}">
@endif
<div class="field">
<label for="title">{{ __('public.new.fields.title') }}</label>
<input type="text" id="title" name="title" value="{{ $titleValue }}" maxlength="120" autocomplete="off" spellcheck="false" dir="auto" @if ($messages('title') !== []) aria-invalid="true" aria-describedby="title-error" @endif>
<x-field-error id="title-error" :messages="$messages('title')" />
</div>
<div class="field">
<label for="content" class="sr-only">{{ __('public.home.box_label') }}</label>
<textarea id="content" name="content" class="paste-input" dir="ltr" rows="14" cols="80" required spellcheck="false" autocapitalize="off" autocomplete="off" @unless ($forking || $summary !== []) autofocus @endunless placeholder="{{ __('public.new.placeholder') }}" @if ($messages('content') !== []) aria-invalid="true" aria-describedby="content-error" @endif>
{{ $values['content'] }}</textarea>
<x-field-error id="content-error" :messages="$messages('content')" />
</div>
@include('paste.partials.photos-form')
@include('paste.partials.who', ['whoMode' => 'create', 'who' => $who ?? ($values['visibility'] ?? 'public'), 'canPrivate' => $canPrivate ?? ! $guest, 'contest' => $contestEntry, 'whoErrors' => $messages('visibility')])
@include('paste.partials.options', ['optionsMode' => 'create'])
@if ($forkEncrypted)
<script type="application/json" id="doxland-e2e-fork-envelope">{{ $forkEnvelope }}</script>
@endif
<div class="submit">
<x-button :primary="true">{{ __('public.new.submit') }}</x-button>
@if ($powRequired)
<x-pow :challenge="$challenge" />
@else
<span class="status" data-form-status aria-live="polite"></span>
@endif
</div>
@if ($guest)
<p class="hint">{{ __('public.new.guest_hint') }}</p>
@endif
</form>
@endsection

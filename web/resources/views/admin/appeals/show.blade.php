@use('App\View\Format')
@extends('layouts.site')
@php
    $state = in_array($appeal->status, ['open', 'granted', 'denied', 'closed'], true) ? $appeal->status : 'closed';
@endphp

@section('title', __('admin.appeals.detail').' - '.__('admin.title'))
@section('robots', 'noindex, nofollow')

@push('scripts')
@vite('resources/ts/entries/admin.ts')
@endpush

@section('content')
<div class="panel">
@include('admin.partials.head', ['section' => 'appeals'])
<h3>{{ __('admin.appeals.detail') }} <code class="id" title="{{ $appeal->id }}">{{ $appeal->id }}</code></h3>
<p class="actions"><a href="{{ $state === 'open' ? route('admin.appeals') : route('admin.appeals.status', ['status' => $state]) }}">[&nbsp;{{ __('admin.appeals.back.'.$state) }}&nbsp;]</a></p>
<x-table :caption="__('admin.appeals.detail')" class="kv">
<tbody>
<tr><th scope="row">{{ __('admin.appeals.columns.status') }}</th><td><span @class(['tag-danger' => $state === 'open'])>{{ __('admin.appeals.statuses.'.$state) }}</span></td></tr>
<tr><th scope="row">{{ __('admin.appeals.columns.owner') }}</th><td><x-name :user="$appeal->ownerRef ?? null" :name="$appeal->ownerName" context="admin" /></td></tr>
<tr><th scope="row">{{ __('admin.appeals.columns.against') }}</th><td>{{ __('admin.pastes.statuses.'.($appeal->against === 'removed' ? 'removed' : 'hidden')) }}</td></tr>
<tr><th scope="row">{{ __('admin.appeals.columns.filed') }}</th><td>{{ Format::timeTag($appeal->createdAt) }}</td></tr>
<tr><th scope="row">{{ __('admin.appeals.columns.reason') }}</th><td><div class="pre-wrap" dir="auto">{{ $appeal->reason }}</div></td></tr>
@if ($appeal->decidedAt !== null)
<tr><th scope="row">{{ __('admin.appeals.columns.decided') }}</th><td>{{ Format::timeTag($appeal->decidedAt) }}@if ($appeal->decidedByName !== null) <span class="meta">·</span> <x-name :user="$appeal->decidedByRef ?? null" :name="$appeal->decidedByName" context="admin" />@endif</td></tr>
<tr><th scope="row">{{ __('admin.appeals.columns.note') }}</th><td>@if ($appeal->decisionNote === '')<span class="meta">-</span>@else<div class="pre-wrap" dir="auto">{{ $appeal->decisionNote }}</div>@endif</td></tr>
@endif
</tbody>
</x-table>
<h3>{{ __('admin.appeals.paste') }}</h3>
@include('admin.partials.paste-summary', ['paste' => $paste])
@if ($paste !== null)
<p class="actions"><a href="{{ route('admin.pastes.show', ['id' => $paste->id]) }}">[&nbsp;{{ __('admin.appeals.open_paste') }}&nbsp;]</a></p>
@endif
<h3>{{ __('admin.pastes.reports') }} ({{ Format::number(count($reports)) }})</h3>
@include('admin.partials.report-rows', ['reports' => $reports])
<h3>{{ __('admin.pastes.flags') }} ({{ Format::number(count($flags)) }})</h3>
@include('admin.partials.flag-rows', ['flags' => $flags])
@include('admin.partials.notes', ['notes' => $notes, 'noteTarget' => route('admin.pastes.notes', ['id' => $appeal->pasteId])])
@if ($state === 'open')
<form method="post" action="{{ route('admin.appeals.decide', ['uuid' => $appeal->id]) }}" class="pform">
@csrf
<fieldset class="zone" id="decide">
<legend><h3>{{ __('admin.appeals.decide') }}</h3></legend>
<button type="submit" class="sr-only" disabled tabindex="-1" aria-hidden="true"></button>
<p class="hint">{{ __('admin.appeals.decide_hint') }}</p>
<div class="fields">
<label for="decision-note">{{ __('admin.appeals.decision_note') }}</label>
<div class="ctl">
<textarea id="decision-note" name="note" rows="4" maxlength="{{ $noteMax }}" data-remaining dir="auto" aria-describedby="decision-note-hint"></textarea>
<span class="hint" id="decision-note-hint">{{ __('admin.appeals.decision_note_hint') }}</span>
</div>
<div class="after"><label class="check"><input type="checkbox" name="confirm" value="1" required>{{ __('admin.common.confirm') }}</label></div>
<div class="after acts">
<x-button name="decision" value="grant" data-confirm="{{ __('admin.appeals.grant_confirm', ['id' => $appeal->pasteId]) }}">{{ __('admin.appeals.grant') }}</x-button>
<x-button danger name="decision" value="deny" data-confirm="{{ __('admin.appeals.deny_confirm', ['id' => $appeal->pasteId]) }}">{{ __('admin.appeals.deny') }}</x-button>
</div>
</div>
</fieldset>
</form>
@endif
</div>
@endsection

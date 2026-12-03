@use('App\View\Format')
@use('Illuminate\Support\Facades\Lang')
@extends('layouts.site')

@section('title', __('admin.jobs.title').' - '.__('admin.title'))
@section('robots', 'noindex, nofollow')

@push('scripts')
@vite('resources/ts/entries/admin.ts')
@endpush

@section('content')
<div class="panel">
@include('admin.partials.head', ['section' => 'jobs'])
<h3>{{ __('admin.jobs.title') }} / {{ __('admin.jobs.states.'.$state) }}</h3>
@include('admin.partials.status-filter', [
    'current' => $state,
    'statuses' => ['dead' => route('admin.jobs'), 'queued' => route('admin.jobs.status', ['state' => 'queued']), 'running' => route('admin.jobs.status', ['state' => 'running'])],
    'labels' => __('admin.jobs.states'),
])
<p>{{ __('admin.jobs.text_'.$state) }}</p>
@if ($jobs !== [])
<x-table :rows="count($jobs)" :caption="__('admin.jobs.title')" class="stack">
<thead>
<tr>
<th scope="col" class="shrink num">{{ __('admin.jobs.columns.id') }}</th>
<th scope="col" class="shrink">{{ __('admin.jobs.columns.kind') }}</th>
<th scope="col" class="shrink num">{{ __('admin.jobs.columns.attempts') }}</th>
<th scope="col">{{ __('admin.jobs.columns.last_error') }}</th>
<th scope="col" class="shrink">{{ $state === 'dead' ? __('admin.jobs.columns.finished') : __('admin.jobs.columns.run_at') }}</th>
<th scope="col" class="shrink">{{ __('admin.jobs.columns.created') }}</th>
@if ($state === 'dead')
<th scope="col" class="shrink">{{ __('admin.jobs.columns.actions') }}</th>
@endif
</tr>
</thead>
<tbody>
@foreach ($jobs as $job)
@php
    $when = $state === 'dead' ? ($job->finishedAt ?? $job->runAt) : $job->runAt;
    $error = $job->lastError;
@endphp
<tr>
<td class="num" data-label="{{ __('admin.jobs.columns.id') }}"><span class="v">{{ Format::number($job->id) }}</span></td>
<td class="nowrap" data-label="{{ __('admin.jobs.columns.kind') }}"><span class="v"><code>{{ $job->kind }}</code></span></td>
<td class="num" data-label="{{ __('admin.jobs.columns.attempts') }}"><span class="v"><span @class(['tag-danger' => $job->attempts >= $job->maxAttempts])>{{ __('admin.jobs.attempts', ['done' => Format::number($job->attempts), 'max' => Format::number($job->maxAttempts)]) }}</span></span></td>
<td data-label="{{ __('admin.jobs.columns.last_error') }}"><span class="v">@if ($error === null || $error === '')<span class="meta">-</span>@else<code>{{ $error }}</code>@if (Lang::has('admin.jobs.errors.'.$error)) <span class="meta">{{ __('admin.jobs.errors.'.$error) }}</span>@endif @endif</span></td>
<td class="nowrap" data-label="{{ $state === 'dead' ? __('admin.jobs.columns.finished') : __('admin.jobs.columns.run_at') }}"><span class="v"><time datetime="{{ Format::iso($when) }}">{{ Format::time($when) }}</time></span></td>
<td class="nowrap" data-label="{{ __('admin.jobs.columns.created') }}"><span class="v"><time datetime="{{ Format::iso($job->createdAt) }}">{{ Format::time($job->createdAt) }}</time></span></td>
@if ($state === 'dead')
<td class="nowrap" data-label="{{ __('admin.jobs.columns.actions') }}">
<div class="v"><form method="post" action="{{ route('admin.jobs.retry', ['id' => $job->id]) }}" class="inline-act">
@csrf
<label class="check"><input type="checkbox" name="confirm" value="1" required>{{ __('admin.common.confirm_short') }}</label>
<button type="submit" class="linkish" data-confirm="{{ __('admin.jobs.retry_confirm', ['id' => $job->id, 'kind' => $job->kind]) }}">[&nbsp;{{ __('admin.jobs.retry') }}&nbsp;]</button>
</form></div>
</td>
@endif
</tr>
@endforeach
</tbody>
</x-table>
@else
<p class="empty-box">{{ __('admin.jobs.none_'.$state) }}</p>
@endif
<x-pager :next="$next" />
@if ($state === 'dead')
<p class="hint">{{ __('admin.common.reauth_hint') }}</p>
@endif
</div>
@endsection

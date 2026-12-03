@use('App\View\Format')
@extends('layouts.site')

@section('title', __('admin.flags.title').' - '.__('admin.title'))
@section('robots', 'noindex, nofollow')

@push('scripts')
@vite('resources/ts/entries/admin.ts')
@endpush

@section('content')
<div class="panel">
@include('admin.partials.head', ['section' => 'flags'])
<h3>{{ __('admin.flags.title') }} / {{ __('admin.flags.statuses.'.$status) }}</h3>
@include('admin.partials.status-filter', [
    'current' => $status,
    'statuses' => ['open' => route('admin.flags'), 'confirmed' => route('admin.flags.status', ['status' => 'confirmed']), 'dismissed' => route('admin.flags.status', ['status' => 'dismissed'])],
    'labels' => __('admin.flags.statuses'),
])
<p class="hint">{{ __('admin.flags.review_only') }} {{ __('admin.flags.severity_legend') }}</p>
@if ($flags !== [])
<x-table :rows="count($flags)" :caption="__('admin.flags.title')" class="stack">
<thead>
<tr>
@if ($status === 'open')
<th scope="col" class="c-pick"><span class="sr-only">{{ __('admin.bulk.select') }}</span></th>
@endif
<th scope="col" class="shrink">{{ __('admin.flags.columns.flag') }}</th>
<th scope="col" class="shrink">{{ __('admin.flags.columns.severity') }}</th>
<th scope="col" class="shrink">{{ __('admin.flags.columns.type') }}</th>
<th scope="col" class="shrink">{{ __('admin.flags.columns.paste') }}</th>
<th scope="col">{{ __('admin.flags.columns.summary') }}</th>
<th scope="col" class="shrink">{{ __('admin.flags.columns.found') }}</th>
</tr>
</thead>
<tbody>
@foreach ($flags as $flag)
<tr>
@if ($status === 'open')
<td class="c-pick" data-label="{{ __('admin.bulk.select') }}"><span class="v"><input type="checkbox" name="targets[]" value="{{ $flag->id }}" form="bulk" aria-label="{{ __('admin.bulk.select_target', ['target' => substr($flag->id, -8)]) }}"></span></td>
@endif
<td class="nowrap" data-label="{{ __('admin.flags.columns.flag') }}"><span class="v"><a href="{{ route('admin.flags.show', ['uuid' => $flag->id]) }}"><code title="{{ $flag->id }}">{{ substr($flag->id, -8) }}</code></a></span></td>
<td class="nowrap" data-label="{{ __('admin.flags.columns.severity') }}"><span class="v">@include('admin.partials.severity', ['severity' => $flag->severity])</span></td>
<td class="nowrap" data-label="{{ __('admin.flags.columns.type') }}"><span class="v">{{ __('admin.flags.types.'.$flag->flagType) }}</span></td>
<td class="nowrap" data-label="{{ __('admin.flags.columns.paste') }}"><span class="v"><a href="{{ route('admin.pastes.show', ['id' => $flag->pasteId]) }}"><code>{{ $flag->pasteId }}</code></a></span></td>
<td data-label="{{ __('admin.flags.columns.summary') }}"><span class="v"><span class="clip" title="{{ $flag->summary }}"><bdi>{{ $flag->summary }}</bdi></span></span></td>
<td class="nowrap" data-label="{{ __('admin.flags.columns.found') }}"><span class="v"><time datetime="{{ Format::iso($flag->createdAt) }}">{{ Format::time($flag->createdAt) }}</time></span></td>
</tr>
@endforeach
</tbody>
</x-table>
@if ($status === 'open')
@include('admin.partials.bulk', ['kind' => 'flag', 'actions' => ['flag.confirm', 'flag.dismiss']])
@endif
@else
<x-empty :text="__('admin.flags.none')" />
@endif
<x-pager :next="$next" />
</div>
@endsection

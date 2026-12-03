@use('App\Core\Data\ModGroup')
@use('App\View\Format')
@use('App\View\Rows')
@extends('layouts.site')
@php
    $groupRows = array_values(array_filter(Rows::items($items ?? []), static fn (mixed $row): bool => $row instanceof ModGroup));
@endphp

@section('title', __('admin.groups.title').' - '.__('admin.title'))
@section('robots', 'noindex, nofollow')

@push('scripts')
@vite('resources/ts/entries/admin.ts')
@endpush

@section('content')
<div class="panel">
@include('admin.partials.head', ['section' => 'groups'])
<h3>{{ __('admin.groups.title') }}</h3>
<p class="hint">{{ __('admin.groups.intro') }}</p>
@if ($groupRows === [])
<p class="empty-box">{{ __('admin.groups.empty') }}</p>
@else
<x-table :rows="count($groupRows)" :caption="__('admin.groups.title')" class="stack">
<thead>
<tr>
<th scope="col">{{ __('admin.groups.columns.group') }}</th>
<th scope="col" class="shrink">{{ __('admin.groups.columns.family') }}</th>
<th scope="col" class="shrink">{{ __('admin.groups.columns.members') }}</th>
<th scope="col" class="shrink">{{ __('admin.groups.columns.reports') }}</th>
<th scope="col" class="shrink">{{ __('admin.groups.columns.state') }}</th>
<th scope="col" class="shrink">{{ __('admin.groups.columns.created') }}</th>
</tr>
</thead>
<tbody>
@foreach ($groupRows as $groupRow)
<tr>
<td class="nowrap" data-label="{{ __('admin.groups.columns.group') }}"><span class="v"><a href="{{ url('/admin/groups/'.$groupRow->gid) }}" dir="ltr"><code>{{ mb_substr($groupRow->gid, 0, 8) }}</code></a></span></td>
<td class="nowrap" data-label="{{ __('admin.groups.columns.family') }}"><span class="v">{{ $groupRow->crewTag !== null ? __('admin.groups.family.crew', ['tag' => '<'.mb_strtoupper($groupRow->crewTag).'>']) : __('admin.groups.family.group') }}</span></td>
<td class="num" data-label="{{ __('admin.groups.columns.members') }}"><span class="v">{{ Format::number($groupRow->members) }}</span></td>
<td class="num" data-label="{{ __('admin.groups.columns.reports') }}"><span class="v">{{ Format::number($groupRow->reportsOpen) }}</span></td>
<td class="nowrap" data-label="{{ __('admin.groups.columns.state') }}"><span class="v">{{ __('admin.groups.state.'.($groupRow->state === 'active' ? 'active' : 'closed')) }}</span></td>
<td class="nowrap" data-label="{{ __('admin.groups.columns.created') }}"><span class="v">{{ $groupRow->createdDay }}</span></td>
</tr>
@endforeach
</tbody>
</x-table>
@endif
<x-pager :next="$next ?? null" />
</div>
@endsection

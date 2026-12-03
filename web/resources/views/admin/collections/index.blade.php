@extends('layouts.site')

@section('title', __('admin.collections.title').' - '.__('admin.title'))
@section('robots', 'noindex, nofollow')

@push('scripts')
@vite('resources/ts/entries/admin.ts')
@endpush

@section('content')
<div class="panel">
@include('admin.partials.head', ['section' => 'collections'])
<h3>{{ __('admin.collections.title') }} / {{ $status === null ? __('admin.common.all') : __('admin.collections.statuses.'.$status) }}</h3>
@include('admin.partials.status-filter', [
    'current' => $status ?? 'all',
    'statuses' => [
        'all' => route('admin.collections'),
        'active' => route('admin.collections.status', ['status' => 'active']),
        'hidden' => route('admin.collections.status', ['status' => 'hidden']),
    ],
    'labels' => ['all' => __('admin.common.all')] + (array) __('admin.collections.statuses'),
])
<p class="hint">{{ __('admin.collections.text') }}</p>
@include('collection.partials.list', ['collections' => $collections, 'staff' => true, 'empty' => __('admin.collections.none')])
<x-pager :next="$next" />
</div>
@endsection

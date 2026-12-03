@extends('layouts.site')

@section('title', __('community.friends.title'))
@section('robots', 'noindex, nofollow')

@section('content')
@include('community.friends.partials.page', ['friendsTab' => 'requests'])
@endsection

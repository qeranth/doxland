@use('App\Core\Data\Page')
@use('App\View\Format')
@use('App\View\JsonScript')
@php
    $threadItems = $comments instanceof Page ? $comments->items : $comments;
    $threadCan = ($canReact ?? false) === true;
    $threadPremium = ($premiumReactions ?? false) === true;
    $threadExpand = ($expandThreads ?? false) === true;
    $threadContinued = ($continued ?? false) === true;
    $threadIsland = [];
    $threads = [];
    $threadIndex = [];
    foreach ($threadItems as $threadComment) {
        if ($threadComment->envelope !== null) {
            $threadIsland[] = ['id' => $threadComment->id, 'envelope' => $threadComment->envelope];
        }
        $threadRoot = $threadComment->rootId ?? $threadComment->id;
        if (! array_key_exists($threadRoot, $threadIndex)) {
            $threadIndex[$threadRoot] = count($threads);
            $threads[] = ['root' => $threadRoot, 'items' => []];
        }
        $threads[$threadIndex[$threadRoot]]['items'][] = $threadComment;
    }
@endphp
<section class="comments" id="comments" aria-labelledby="comments-title">
<h2 id="comments-title">{{ __('public.comments.title', ['count' => Format::number($paste->commentCount)]) }}</h2>
@if ($threads === [])
<p class="empty">{{ __('public.comments.empty') }}</p>
@endif
@foreach ($threads as $thread)
@php
    $threadFirst = $thread['items'][0];
    $threadRootPresent = $threadFirst->id === $thread['root'];
    $threadReplies = $threadRootPresent ? array_slice($thread['items'], 1) : $thread['items'];
    $threadShown = $threadExpand || count($threadReplies) <= 3 ? $threadReplies : array_slice($threadReplies, 0, 2);
    $threadRest = array_slice($threadReplies, count($threadShown));
@endphp
<div class="thread" data-thread>
@if ($threadRootPresent)
@include('paste.partials.comment-entry', ['entry' => $threadFirst])
@else
<p class="c-placeholder">{{ $loop->first && $threadContinued ? __('public.comments.continued') : __('public.comments.gone') }}</p>
@endif
@foreach ($threadShown as $threadReply)
@include('paste.partials.comment-entry', ['entry' => $threadReply])
@endforeach
@if ($threadRest !== [])
<details class="more-replies">
<summary>[&nbsp;{{ trans_choice('public.comments.show_replies', count($threadRest), ['count' => Format::number(count($threadRest))]) }}&nbsp;]</summary>
@foreach ($threadRest as $threadReply)
@include('paste.partials.comment-entry', ['entry' => $threadReply])
@endforeach
</details>
@endif
</div>
@endforeach
@if ($threadIsland !== [])
<script type="application/json" id="doxland-e2e-comments">{{ JsonScript::encode($threadIsland) }}</script>
@endif
@if (! $paste->encrypted && $viewer->canComment && is_array($mentionNames ?? null) && $mentionNames !== [])
<script type="application/json" id="doxland-mention-names">{{ JsonScript::encode(array_values($mentionNames)) }}</script>
@endif
<x-pager :next="$commentsNext ?? null" />
@if ($withForm)
@if ($viewer->canComment)
@include('paste.partials.comment-form', ['formId' => 'comment-body', 'parent' => null, 'formToken' => $commentFormToken ?? null, 'primary' => true])
@elseif (! $paste->commentsEnabled && $paste->status === 'active')
<p class="meta">{{ __('public.comments.closed') }}</p>
@elseif (auth()->guest() && $paste->status === 'active' && $paste->visibility !== 'private')
<p class="meta"><a class="act" href="{{ $paste->encrypted ? url('/login') : route('login.back', ['path' => 'p/'.$paste->id]) }}">[&nbsp;{{ __('public.comments.sign_in') }}&nbsp;]</a></p>
@endif
@endif
</section>

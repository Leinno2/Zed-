function result = synchronize(target, root, tracked)
previous = jsondecode(tracked);
beforePath = path;
beforeFolder = pwd;
try
    assert(isfolder(target) && isfolder(root), 'ZedMath:Directory', '目标目录已不存在。');
    current = folders(beforePath);
    owned = cellstr(string(previous.owned));
    if ~isempty(owned)
        [retained, positions] = ismember(lower(string(owned)),lower(string(current)));
        anchor = find(strcmpi(current,previous.anchor),1,'last');
        if isempty(anchor)
            owned = {};
        else
            % A manual addpath can move an automatically appended folder to the front.
            kept = retained & positions > anchor;
            owned = owned(kept);
            if ~issorted(positions(kept))
                owned = {};
            end
        end
    end
    if ~isfield(previous,'recursive') || previous.recursive
        desired = folders(genpath(root));
    else
        % MATLAB resolves package, private and class members via the parent.
        desired = {root};
    end
    assert(any(strcmpi(desired,root)), 'ZedMath:EmptyRoot','无法递归读取搜索目录。');
    remove = owned(~ismember(lower(string(owned)),lower(string(desired))));
    if ~isempty(remove)
        rmpath(remove{:});
        owned = owned(ismember(lower(string(owned)),lower(string(desired))));
    end
    cd(target);
    current = folders(path);
    missing = desired(~ismember(lower(string(desired)),lower(string(current))));
    if ~isempty(missing)
        addpath(missing{:},'-end');
        owned = [owned(:);missing(:)];
    end
    actual = folders(path);
    assert(strcmpi(pwd,target) && all(ismember(lower(string(desired)),lower(string(actual)))), ...
        'ZedMath:SyncFailed','当前目录或搜索路径校验失败。');
    automatic = ismember(lower(string(actual)),lower(string(owned)));
    state.owned = actual(automatic);
    state.anchor = '';
    first = find(automatic,1);
    if ~isempty(first) && first > 1
        state.anchor = actual{first-1};
    end
    state.folder = pwd;
    result = jsonencode(state);
catch cause
    try
        cd(beforeFolder);
        path(beforePath);
    catch rollback
        cause = addCause(cause,rollback);
    end
    error('ZedMath:Directory','%s  当前目录为 %s。',cause.message,pwd);
end
end

function entries = folders(text)
entries = strsplit(text,pathsep);
entries = entries(~cellfun(@isempty,entries));
entries = entries(:);
end

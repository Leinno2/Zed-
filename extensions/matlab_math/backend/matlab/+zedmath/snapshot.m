function result = snapshot(request)
options = jsondecode(request);
variables = evalin('base','builtin(''whos'')');
if ~isfield(options,'name')
    first = options.start + 1;
    stop = min(first + options.count - 1,numel(variables));
    assert(options.start >= 0 && options.count >= 1 && options.count <= 500);
    items = cell(max(0, stop-first+1),1);
    for index = first:stop
        variable = variables(index);
        entry.name = variable.name;
        entry.type = variable.class;
        entry.size = variable.size;
        entry.viewable = numel(variable.size) == 2 && supported(variable.class);
        if entry.viewable && ~strcmp(variable.class,'table') && prod(variable.size) <= 8
            entry.value = summary(evalin('base',variable.name));
        else
            entry.value = sprintf('%s %s',strjoin(string(variable.size),' × '),variable.class);
        end
        items{index-first+1} = entry;
    end
    response.items = items;
    response.total = numel(variables);
else
    index = find(strcmp({variables.name}, options.name),1);
    if isempty(index)
        result = '{"missing":true}';
        return
    end
    variable = variables(index);
    if ~isvarname(variable.name) || ~supported(variable.class) || numel(variable.size)~=2
        result = '{"missing":true}';
        return
    end
    assert(options.row >= 0 && options.rows >= 1 && options.rows <= 80 ...
        && options.column >= 0 && options.columns >= 1 && options.columns <= 20, ...
        'ZedMath:Range','请求超出可读范围。');
    response = readPage(evalin('base',variable.name),variable,options);
end
result = jsonencode(response);
end

function valid = supported(kind)
valid = any(strcmp(kind,{'double','single','int8','uint8','int16','uint16','int32','uint32', ...
    'int64','uint64','logical','char','string','cell','table','categorical','datetime','duration'}));
end

function response = readPage(value,variable,options)
rows = options.row+1:min(variable.size(1),options.row+options.rows);
columns = options.column+1:min(variable.size(2),options.column+options.columns);
response.size = variable.size;
response.type = variable.class;
response.labels = cellstr(string(rows));
response.headers = cellstr(string(columns));
response.rows = cell(1,numel(rows));
if strcmp(variable.class,'table')
    response.headers = value.Properties.VariableNames(columns);
    if ~isempty(value.Properties.RowNames)
        response.labels = value.Properties.RowNames(rows);
    end
end
for row = 1:numel(rows)
    values = cell(1,numel(columns));
    for column = 1:numel(columns)
        if strcmp(variable.class,'table')
            field = value.(response.headers{column});
            kind = builtin('class',field);
            if supported(kind) && ~strcmp(kind,'table') && ismatrix(field)
                width = min(size(field,2), 160);
                item = field(rows(row),1:width);
                if ischar(item)
                    values{column} = shorten(item);
                elseif size(field,2) > width
                    values{column} = sprintf('1 × %d %s',size(field,2),kind);
                else
                    values{column} = summary(item);
                end
            else
                values{column} = ['<' kind '>'];
            end
        else
            values{column} = summary(value(rows(row),columns(column)));
        end
    end
    response.rows{row} = values;
end
end

function text = summary(item)
kind = builtin('class',item);
if ~supported(kind) || strcmp(kind,'table')
    text = ['<' kind '>'];
elseif isempty(item)
    text = '[]';
elseif ischar(item)
    text = shorten(reshape(item.',1,[]));
elseif numel(item) > 8
    text = sprintf('%s %s',strjoin(string(size(item)),' × '),kind);
elseif ~isscalar(item)
    values = arrayfun(@(index) scalar(item(index)),1:numel(item),'UniformOutput',false);
    text = shorten(['[' strjoin(values,', ') ']']);
else
    text = scalar(item);
end
end

function text = scalar(value)
if iscell(value)
    entry = value{1};
    kind = builtin('class',entry);
    if supported(kind) && ~any(strcmp(kind,{'cell','table'})) && (isscalar(entry) || (ischar(entry) && isrow(entry)))
        text = summary(entry);
    else
        text = ['<' kind '>'];
    end
elseif islogical(value)
    if value
        text = 'true';
    else
        text = 'false';
    end
elseif isinteger(value)
    text = char(string(value));
elseif isnumeric(value)
    value = full(value);
    if isreal(value)
        text = sprintf('%.15g',value);
    else
        text = sprintf('%.15g%+.15gi',real(value),imag(value));
    end
else
    display = string(value);
    if ismissing(display)
        text = '<missing>';
    else
        text = shorten(char(display));
    end
end
end

function text = shorten(text)
if numel(text) > 160
    last = 159;
    if double(text(last)) >= 55296 && double(text(last)) <= 56319
        last = last - 1;
    end
    text = [text(1:last) '…'];
end
end
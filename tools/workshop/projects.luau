-- Only bundled examples and the host-selected Game entry. Never evaluate a file.
return function(ui,s,examples)
    local selected, column, line, offset, pages = 1,0,1,1,{}
    local function reset()
        column,line,offset,pages = 0,1,1,{}
    end
    return function(row,rows,event,key,x,y,width,height)
        local item = examples[s.example]
        local pos, nextLine, top = offset,line,48
        local spans, actions = {},{}
        local columns = (width-80)//8
        if columns < 1 then columns = 1 end
        if columns > 160 then columns = 160 end
        if s.running then
            row('stop','Stop',8,8,76,32)
            row('restart','Restart',88,8,84,32)
            row(false,item and item.name or 'Saved project',184,8,width-192,32)
        else
            row('back',project and 'Scene' or 'Back',8,8,76,32)
            if item then
                row('run',item.window and 'Run' or 'Check',88,8,76,32)
                row('copy','Duplicate',168,8,92,32)
                row(false,item.name..'  /  Read only',272,8,width-280,32)
                local w = (width-16)//#examples
                for i,e in examples do
                    local id = 'example:'..e.name
                    row(id,e.capability,8+(i-1)*w,48,w-4,30,i==s.example)
                    actions[id] = i
                end
                top = 84
                for start = 1,#item.description,columns do
                    row(false,item.description:sub(start,start+columns-1),8,top,width-16,20)
                    top += 20
                end
                for i,f in item.files do
                    local id = 'file:'..f.name
                    row(id,f.name,8+(i-1)*130,top,126,28,i==selected)
                    actions[id] = i
                end
                top += 34
            else
                row('run','Run saved',88,8,86,32)
                row('check','Check',178,8,64,32)
                row(false,'main.luau  /  Select a line to edit',250,8,width-258,32)
            end
        end
        local src = item and item.files[selected].source or s.source
        if src and not s.running then
            local more = false
            while pos <= #src and top+24 <= height-76 and nextLine-line < 24 do
                local eol = src:find('\n',pos,true) or #src+1
                local last = if src:sub(eol-1,eol-1)=='\r' then eol-2 else eol-1
                local id = 'line:'..nextLine
                spans[id] = {pos,last}
                local text = src:sub(pos+column,if last<pos+column+columns then last else pos+column+columns-1):gsub('[\128-\255]','?')
                row(not item and id,string.format('%5d  ',nextLine)..text,8,top,width-16,23)
                if last-pos+1 > column+columns then more = true end
                pos,nextLine,top = eol+1,nextLine+1,top+24
            end
            if #pages>0 then row('prev','Previous',8,height-72,86,28) end
            if pos<=#src then row('next','Next',98,height-72,64,28) end
            if column>0 then row('left','Left',166,height-72,60,28) end
            if more then row('right','Right',230,height-72,60,28) end
        end
        if event == 'paint' then
            local status = s.message
            if status == '' and s.typing then
                local prompt = s.typing=='copy' and 'New folder here: ' or 'Enter to save line: '
                local visible = columns-#prompt
                if visible < 1 then visible = 1 end
                status = prompt..s.input:sub(-visible):gsub('[\128-\255]','?')..'_'
            end
            row(false,status,8,height-34,width-16,28)
            return
        end
        if event == 'Escape' then
            if s.typing then s.typing,s.candidate,s.message=nil,nil,'' return end
            if s.running then s.request='stop' return end
        elseif s.typing then
            if event=='text' then
                if #s.input+#key>255 then s.overflow=true s.message='255 bytes maximum. Backspace to shorten.' return end
                s.input,s.message=s.input..key,''
            elseif event=='Backspace' then
                s.input,s.message,s.overflow=s.input:gsub('[%z\1-\127\194-\244][\128-\191]*$',''),'',nil
            elseif event=='Enter' and not s.overflow then
                if s.typing=='copy' then
                    s.folder,s.typing,s.request=s.input,nil,'copy'
                else
                    s.candidate=src:sub(1,s.first-1)..s.input..src:sub(s.last+1)
                    s.request='saveLine'
                end
            end
            return
        end
        local a = ui.update(rows,s,event,x,y)
        if event=='Escape' then a='back' end
        if not a then return end
        s.capture,s.message,s.overflow=nil,'',nil
        if a=='back' then
            s.focus = item and 'examples' or 'source'
            s.panel,s.source,s.example = nil,nil,nil
            selected=1
            reset()
        elseif a=='run' or a=='check' or a=='stop' or a=='restart' then
            if a~='restart' then s.mode=a end
            s.request=s.mode
        elseif a=='copy' then s.typing,s.input='copy',''
        elseif actions[a] then
            if a:match('^example:') then s.example,selected=actions[a],1 else selected=actions[a] end
            reset()
        elseif a=='next' then
            pages[#pages+1]={line,offset}
            line,offset,column=nextLine,pos,0
            s.focus='prev'
        elseif a=='prev' then
            line,offset,column=pages[#pages][1],pages[#pages][2],0
            pages[#pages]=nil
            s.focus='next'
        elseif a=='left' then column=if column>columns then column-columns else 0
        elseif a=='right' then column+=columns
        elseif spans[a] then
            s.first,s.last=spans[a][1],spans[a][2]
            if s.last-s.first>=255 then s.message='Use an external editor for long lines' return end
            s.typing,s.input='line',src:sub(s.first,s.last)
        end
    end
end

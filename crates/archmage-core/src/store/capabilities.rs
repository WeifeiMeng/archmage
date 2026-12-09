use super::Store;
use crate::{
    capability::{
        BUILTIN_PROMPT_VERSION, CapabilityConfiguration, CapabilityConfigurationInput,
        CustomCapabilityInput, WorkspaceAccess, is_custom_capability_key,
    },
    error::{Error, Result},
};
use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params, types::Type};
use serde::{
    Serialize,
    de::{DeserializeOwned, value::StringDeserializer},
};

fn text_enum<T: DeserializeOwned>(row: &Row<'_>, index: usize) -> rusqlite::Result<Option<T>> {
    row.get::<_, Option<String>>(index)?
        .map(|value| {
            T::deserialize(StringDeserializer::<serde::de::value::Error>::new(value)).map_err(
                |error| {
                    rusqlite::Error::FromSqlConversionFailure(index, Type::Text, Box::new(error))
                },
            )
        })
        .transpose()
}

fn json_column<T: DeserializeOwned>(row: &Row<'_>, index: usize) -> rusqlite::Result<T> {
    serde_json::from_str(&row.get::<_, String>(index)?).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(index, Type::Text, Box::new(error))
    })
}

fn configuration_row(row: &Row<'_>) -> rusqlite::Result<CapabilityConfiguration> {
    Ok(CapabilityConfiguration {
        key: row.get(0)?,
        display_name: row.get(1)?,
        description: row.get(2)?,
        extra_instructions: row.get(3)?,
        agent_instance_id: row.get(4)?,
        revision: row.get(5)?,
        skills: json_column(row, 6)?,
        tools: json_column(row, 7)?,
        icon: text_enum(row, 8)?.unwrap_or_default(),
        workspace_access: text_enum(row, 9)?,
        prompt_version: BUILTIN_PROMPT_VERSION.into(),
    })
}

fn serialize<T: Serialize>(value: T) -> Result<serde_json::Value> {
    serde_json::to_value(value).map_err(|error| Error::Preflight(error.to_string()))
}

pub(super) fn require_capability_agent(db: &Connection, id: &str) -> Result<()> {
    let instance: Option<(String, bool)> = db
        .query_row(
            "SELECT provider_kind,enabled FROM agent_instances WHERE id=?1",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    if !matches!(instance, Some((ref kind, true)) if kind.parse().is_ok_and(crate::agent::ProviderKind::supported))
    {
        return Err(Error::Preflight(
            "capability requires an enabled supported agent instance".into(),
        ));
    }
    Ok(())
}

impl Store {
    pub fn capability_configurations(&self) -> Result<Vec<CapabilityConfiguration>> {
        let mut query = self.db.prepare(
            "SELECT key,display_name,description,extra_instructions,
                    agent_instance_id,revision,skills_json,tools_json,icon,workspace_access
             FROM (
                SELECT c.key,c.display_name,c.description,c.extra_instructions,
                       b.agent_instance_id,c.revision,c.skills_json,c.tools_json,c.icon,
                       NULL AS workspace_access
                FROM capability_configurations c JOIN capability_bindings b ON b.capability=c.key
                UNION ALL
                SELECT key,display_name,description,extra_instructions,
                       agent_instance_id,revision,skills_json,tools_json,icon,workspace_access
                FROM custom_capabilities
             )
             ORDER BY CASE key WHEN 'designer' THEN 0 WHEN 'coder' THEN 1
                               WHEN 'tester' THEN 2 WHEN 'reviewer' THEN 3 ELSE 4 END,key",
        )?;
        Ok(query
            .query_map([], configuration_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn create_custom_capability(
        &mut self,
        input: &CustomCapabilityInput,
    ) -> Result<CapabilityConfiguration> {
        input.validate()?;
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        require_capability_agent(&tx, &input.agent_instance_id)?;
        let key = format!("custom-{}", uuid::Uuid::new_v4());
        let icon = serialize(input.icon.unwrap_or_default())?;
        let workspace_access = serialize(input.workspace_access)?;
        let configuration = tx.query_row(
            "INSERT INTO custom_capabilities(key,display_name,description,agent_instance_id,icon,workspace_access)
             VALUES(?1,?2,?3,?4,?5,?6)
             RETURNING key,display_name,description,extra_instructions,agent_instance_id,revision,
                       skills_json,tools_json,icon,workspace_access",
            params![
                key,
                input.display_name.trim(),
                input.description.trim(),
                input.agent_instance_id,
                icon.as_str(),
                workspace_access.as_str(),
            ],
            configuration_row,
        )?;
        tx.commit()?;
        Ok(configuration)
    }

    pub fn save_capability_configuration(
        &mut self,
        input: &CapabilityConfigurationInput,
    ) -> Result<()> {
        self.save_capability_configuration_with_workspace_access(input, None)
    }

    pub fn save_capability_configuration_with_workspace_access(
        &mut self,
        input: &CapabilityConfigurationInput,
        workspace_access: Option<WorkspaceAccess>,
    ) -> Result<()> {
        input.validate()?;
        let is_custom = is_custom_capability_key(&input.key);
        if !is_custom && workspace_access.is_some() {
            return Err(Error::Preflight(
                "workspace access can be configured for custom capabilities only".into(),
            ));
        }
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        require_capability_agent(&tx, &input.agent_instance_id)?;
        let skills_json = serde_json::to_string(&input.skills)
            .map_err(|error| Error::Preflight(error.to_string()))?;
        let tools_json = serde_json::to_string(&input.tools)
            .map_err(|error| Error::Preflight(error.to_string()))?;
        let icon = serialize(input.icon)?;
        let icon = icon.as_str();
        let display_name = input.display_name.trim();
        let description = input.description.trim();
        let common: [&dyn rusqlite::ToSql; 8] = [
            &input.key,
            &display_name,
            &description,
            &input.extra_instructions,
            &input.revision,
            &skills_json,
            &tools_json,
            &icon,
        ];
        let changed = if is_custom {
            let workspace_access = serialize(workspace_access)?;
            let mut values = common.to_vec();
            let workspace_access = workspace_access.as_str();
            values.extend(params![input.agent_instance_id, workspace_access]);
            tx.execute(
                "UPDATE custom_capabilities SET display_name=?2,description=?3,
                        extra_instructions=?4,skills_json=?6,tools_json=?7,icon=COALESCE(?8,icon),
                        agent_instance_id=?9,workspace_access=COALESCE(?10,workspace_access),
                        revision=revision+1,updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')
                 WHERE key=?1 AND revision=?5",
                values.as_slice(),
            )?
        } else {
            tx.execute(
                "UPDATE capability_configurations SET display_name=?2,description=?3,
                        extra_instructions=?4,skills_json=?6,tools_json=?7,icon=COALESCE(?8,icon),
                        revision=revision+1,updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')
                 WHERE key=?1 AND revision=?5",
                common.as_slice(),
            )?
        };
        if changed != 1 {
            return Err(Error::Preflight(
                "capability configuration changed; refresh and retry".into(),
            ));
        }
        if !is_custom {
            tx.execute(
                "UPDATE capability_bindings SET agent_instance_id=?2,
                        updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE capability=?1",
                params![input.key, input.agent_instance_id],
            )?;
        }
        tx.commit()?;
        Ok(())
    }
}
